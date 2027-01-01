# Known gaps: closed entries and history

Moved from `docs/gaps.md` on 2026-11-25 (relative links adjusted to this folder): the introduction and summary table as they stood
that day, then the entries of the closed gaps. Open gaps: [gaps.md](../gaps.md).

## Introduction as of 2026-11-25


This is a ranked list of what BIcraft cannot do yet, does slowly, or has not verified. It was
collected on 2026-10-13 (M7.4) from these sources:

- `ROADMAP.md`: ⬜ and 🔄 items
- the "Open questions" and "Known gaps" sections of `docs/formats/*.md`
- `docs/dev/dax-oracle.md`: disagreements with the engine
- the crate docs: the module headers of `crates/engine`, `crates/pbix`, `crates/data` and
  `crates/metadata`, and `crates/xpress9/README.md`
- `docs/dev/mcp.md`
- the benchmark hot spots in [benchmarks-log.md](benchmarks-log.md)

Several milestones were moving while this list was written (M2.4, M5, M7.x, M8), so re-check an
item against `ROADMAP.md` before you start on it.

**Priority** is the impact on users:

| Priority | Meaning |
|---|---|
| **P0** | Blocks a common workflow. |
| **P1** | Hurts a common workflow, or blocks a less common one. |
| **P2** | Hurts a less common workflow, or is a correctness risk that has not been observed yet. |
| **P3** | Nice to have. |

**Effort**: **S** is about a day or less, **M** is a few days, **L** is a week or more.

## Summary as of 2026-11-25

| # | Gap | Priority | Area | Effort | Depends on |
|---|---|---|---|---|---|
| G1 | ~~Structural edits of a PBIX (tables, columns, relationships, data) are not reachable from the CLI or MCP~~ **Fixed** 2026-10-13 | P0 | engine, pbix | L | — |
| G2 | ~~Report edits are not saved into a PBIX or PBIT~~ **Fixed** 2026-10-13 | P0 | engine, pbix, layout | M | — |
| G3 | ~~Conversions PBIX → PBIP and PBIP ↔ PBIT are not reachable~~ **Fixed** 2026-10-14 | P1 | engine, pbixwriter | M | — |
| G4 | ~~DAX validator false accepts (48 of 583 in the last recorded run)~~ **Fixed** 2026-10-13: 916/917 agree, 1 false accept, 0 false rejects | P1 | dax | M | — |
| G5 | ~~`model.validate` and DAX binding are quadratic in the number of measures~~ **Fixed** 2026-10-13 | P1 | model, dax | S | — |
| G6 | ~~Saving a PBIX re-compresses the whole `DataModel`; the XPress9 encoder runs at 5–25 MB/s~~ **Fixed** 2026-10-14: parallel primed chunks, 200–300 MB/s, 32 MB save 11 s → 0.9 s | P1 | xpress9, pbix | M–L | — |
| G7 | ~~No undo or redo, and `batch` is not transactional~~ (done, M1.6) | P1 | engine, mcp | M | — |
| G8 | No published binaries; CI and release workflows have never run (prepared only, nothing is published by policy); ~~`bicraft setup`~~ done (M7.2) | P1 | repo, cli | S–M | publishing decision |
| G9 | ~~Reader fuzzing is in progress~~ **Done** 2026-10-13 (M7.3): smoke tests in CI + cargo-fuzz targets, findings F1–F4 fixed | P1 | all readers | M | — |
| G10 | VertiPaq and ABF layouts of large models — fixed (engine oracle up to 20M rows; incremental refresh, hybrid tables and rare layouts read, kept and written); storage mode and incremental refresh policies authored (2026-11-19), DirectQuery not executed (visuals say "not evaluated: DirectQuery") | P1 | vertipaq, abf | — | — |
| G11 | ~~PBIR schemas are re-parsed on every validation~~ **Fixed** 2026-10-14: compiled once per process, `validate_documents` 1.6–8× faster | P2 | pbir | S | — <!-- perf-guard: ok (BIcraft before and after) --> |
| G12 | Thin PBIX opened in Desktop 2.159.1231.0 (2026-11-23), signed out: the package is read (a live connection to an unreachable Analysis Services server gets Desktop's "cannot connect" dialog), but the `pbiServiceXmlaStyleLive` `powerbi://` connection BIcraft writes fails with a null-reference error and Desktop opens a blank untitled report; the open signed in, against a published model, is **not pursued, by the maintainers' decision (2026-11-24)**: a known limitation; BIcraft reads and edits a thin report's report and reports its live connection (`file.open` `live_connection`, the model error and the Model view say so) | P3 | pbixwriter, engine | — (not pursued) | — |
| G13 | ~~Legacy layout → PBIR is not checked against Desktop's own conversion~~ **Fixed** 2026-10-15: Desktop 2.158 oracle on 8 generated reports, 0 differences after the fixes; left: phone formatting source, visual-object descriptor filtering, image GC, report-model gaps | P3 | layout, report | S | — |
| G14 | Report validation leftovers: date variation names and their date-table columns are checked, and legacy-layout report measures are added, edited and checked (2026-11-24), but neither was tried in Desktop; a scatter chart with the same aggregation in two roles and a one-to-one single-direction relationship are not checked; filters, hierarchies, bookmarks, data roles (incl. condition kinds, related slicer fields, Q&A/AI/scorecard) and report measures are checked (Desktop-calibrated) | P3 | engine | S | — |
| G15 | ~~Renames and removals do not rewrite DAX~~ **Fixed** 2026-10-14 | P2 | engine, dax | M | — |
| G16 | ~~`metadata.sqlitedb` objects that are not mapped~~ **Mostly fixed** 2026-10-14: sets, binding infos, analytics AI metadata, excluded artifacts, level-1000000 properties engine-confirmed; secrets kept opaque byte for byte; Direct Lake mapped from TOM (Desktop's engine refuses it) | P2 | metadata | S | Fabric sample |
| G17 | ~~Writer behaviour Desktop has not confirmed (XPress9 framing and seed, CRC markers, schema drift between releases)~~ **Mostly fixed** 2026-10-15: framing, seed, chunk limit (2 MiB, now enforced), `ErrorCode`, restore checks settled on Desktop 2.158 and its engine; `DictionaryStorage.Size` written as the engine computes it (hash collisions excepted); left: other Desktop releases, Excel CRC markers | P2 | xpress9, abf, metadata, vertipaq | varies | Other Desktop releases |
| G18 | ~~Open PBIR/PBIP questions about what Desktop accepts; the JSON Schema validator implements only a subset~~ **Fixed** 2026-10-14: questions settled with Desktop 2.158, draft-07 validator with a regex engine | P2 | pbir, pbip | S each | — |
| G19 | ~~Gaps in the DAX type vocabulary (flattened multi-section functions; 8 arity deviations)~~ **Mostly fixed** 2026-10-13: repeat groups, new kinds, 5 justified deviations left; filter modifiers typed and placed 2026-10-14 | P2 | dax | M | — |
| G20 | ~~Runtime-only DAX errors (22 in the corpus) are not reported, not even as warnings~~ **Fixed** 2026-10-13: 109 of 110 flagged (`runtime-*` warnings, 2026-10-14), no false warning | P2 | dax | S–M | — |
| G21 | ~~`bicraft-data` evaluates literals only~~ **Mostly fixed** 2026-10-14: a sandboxed M evaluator checked against Desktop (36 of 36 test tables identical), folder sources, DAX calculated tables over model data checked against the engine (66 of 66 probes); 2026-10-23: **Databricks connector** run only when allowed (SQL Statement Execution API, query folding of selections, simple filters and limits) and `model.refresh` into BIcraft's own data snapshot, tested against a local fake of the API, not yet against a workspace; other connectors still reported and never run; M right/full joins and a few conversions remain | P2 | data, databricks, engine | M | — |
| G22 | Patent and OSP coverage of MS-XLDM and the MIT XPress9 code: **researched** 2026-10-14 (maintainers' private notes); counsel review and Patent Map check still open | P2 | legal | — | — |
| G23 | ~~Process start and small-file I/O are 5–10× slower on Windows than on Linux~~ **Done** 2026-10-14: I/O 2–4× faster; process start is the OS floor | P3 | cli, pbir, tmdl | S | — |
| G24 | ~~Edge cases in the TMDL writer and reader~~ **Fixed** 2026-10-14: TOM ↔ BIcraft TMDL round trip verified against TOM (development oracles) | P3 | tmdl | S | — |
| G25 | Unsupported SQLite features (none are used by `metadata.sqlitedb`) — WAL, freelist trunks, auto-vacuum, UTF-16, every page size **checked** 2026-10-14 (101-database SQLite differential, no fix needed) | P3 | sqlite | S–M | — |
| G26 | ~~Open questions about the PBIX package (content types, Zip64, custom visuals, Copilot parts)~~ **Fixed** 2026-10-14: settled on Desktop 2.158; Zip64 writer, `report.custom_visuals`, Copilot containers (layout, encoding, carried on convert, `inspect`), packages over 4 GiB (deferred parts, streamed model read); only the engine's own > 4 GiB output unseen | P3 | opc, pbix | S each | — |
| G27 | ~~In-flight UX milestones (M2.4, M8.1, M8.2)~~ **Done** 2026-10-14 | P3 | report, view | M–L | — |
| G28 | ~~Stale or missing documentation~~ **Fixed** 2026-10-14 | P3 | docs | S | — |
| G29 | Viewer interactivity (M8.3, 2026-10-23): slicers, cross-filtering and highlighting, Ctrl+click, `visualInteractions`, synced slicers, tooltips, navigation, Apply / Clear all slicers **done** in `bicraft view`, aligned on the Desktop 2.159 interaction oracle (click states 180/180 visuals, 12/12 slicer ticks; file states 171/171); left: highlight by two evaluations (no `IGNORE` yet), multi-table multi-point superset, no points in matrices / scatter / waterfall / small multiples (drill, drillthrough and report-page tooltips: G51, 2026-11-06; bookmarks applied by the readers since 2026-11-18: G55), `mcp --view` read-only; since 2026-11-24 BIcraft's ten visuals interact in the app and the viewer (a click, Ctrl+click and the keyboard select a mark's rows and filter the page, other visuals' selections and slicers filter them, a bookmark keeps their selection as the container's `highlight`, the viewer draws them from the renderer's image and hit map); since 2026-11-24 See records of a mark that stands for several points lists the rows of every point (`visual.records {points}`) and the org chart's collapse buttons are clickable (saved by `visual.toggle_node` in the app, the reader's view state in the viewer, `view.interact` `tree_toggle`); left there: the `highlight` written is the public schema's shape, not yet compared with Desktop's | P2 | engine, view | M | `IGNORE` in the DAX evaluator |
| G30 | DAX evaluator coverage: **mostly fixed** 2026-10-23 (`feat/dax-coverage`): ~90 functions added, calculation groups, dynamic format strings, local/UTC clock, `IGNORE`, checked on Desktop 2.159 (`tests/dax_coverage`: 0 wrong value); window functions, balances, `GROUPBY` and natural joins evaluated since 2026-11-18 (lot 20), `ADDMISSINGITEMS`, `SUBSTITUTEWITHINDEX`, `SAMPLE`, `TOPNSKIP` since 2026-11-20; left: the `ADDMISSINGITEMS` subtotal form, `TOPNSKIP` ties, the `*WEEK` balances, visual-calculation forms, wildcards, time zone without `utc_offset_minutes` | P1 | engine | M | — |
| G31 | DAX evaluation speed on large models: **fixed for the bench** 2026-10-24 (`feat/storage-engine`): storage engine under the evaluator (`docs/dev/storage-engine.md`), 22/22 bench queries identical to Desktop from 10 k to 100 M rows in each regime, none refused; left: grouped scans at 100 M, one row per group for very high cardinalities, result serialization, data beyond RAM; next: halving the times (2026-11-19: column-store techniques, ×1.2 to ×2.3 measured at 10 M on the cases they target), beyond RAM (aggregations: G32) | P1 | engine | M | — |
| G32 | Report-derived aggregations: **done for the bench** 2026-10-24 (`feat/report-aggregations`, `docs/dev/storage-engine.md` "Aggregations"): derived from the report's visuals, filters, slicers and measures, chosen under a size rule, built by a background job off the query path, used only when exactly covering; bench cold median about twice as fast with them at 1 M and about nine times as fast at 100 M, start and warm unchanged, 22/22 identical; left: distinct counts under other filters (Q07, Q18), memory budget vs foreground build at 100 M, not kept across sessions, no eager build at `model.refresh`; a report edit keeps the aggregations still selected (10 M, one visual added: 0.75 s instead of 1.55 s), the re-run selection is most of that | P1 | engine | M | G31 |
| G34 | Decomposition trees: **first lot done** 2026-11-04 (`feat/decomposition-tree`): evaluated level by level from the saved state (AI splits re-chosen, sorting, blanks, filters), drawn with Desktop 2.159's geometry, selection and path changes in the viewer; checked on 23 trees recorded in Desktop; left: page.html box, the "+" popup in the egui UI, scroll arrows, a few options | P2 | engine, render | S | — |
| G35 | ~~Every command has its button (M11)~~ **Fixed** 2026-11-05 (`feat/m11-ribbon`, `feat/m11-palette`, `feat/ui-forms-polish`): the registry's tabs, groups and buttons with the session's enabled state, contextual tabs, menus, shortcuts, the command palette (and the title row's search button), the parameters form of any command with a picker for every object kind and the commands' defaults, answers as sortable grids and key/value trees with a JSON toggle, the browser's keyboard (F5 kept, New on Alt+N) | P2 | ui | S | — |
| G36 | Browser document tabs as parallel views: **done** 2026-11-05 (`feat/webui-parallel-views`): each workspace file's tab is a document view on the server with a session of its own (snapshot, events, commands, saves), per-file save check, caps per user and per workspace, idle expiry, memory check, readers' read-only views; Helm and controller values and `/metrics` gauges since `chore/deploy-followups`; left: a tab closed by the browser (not the window) keeps its view until the idle time (its unsaved edits stay in the recovery journal, on by default in the charts) | P2 | mcp, ui, web | S | — |
| G37 | Calendar math through a date crate (M11.9): **done** 2026-11-05 (`feat/m11-chrono`), on `jiff` instead of the unmaintained `chrono` since 2026-11-23 (M11.43): DAX, M, `bicraft-locale` and the readers and writers go through `bicraft_locale::calendar` (jiff), held to the old answers by a differential golden test; left: the timestamps of `bicraft-controller`, of the MCP HTTP request log and file listing and of the UI's Backstage keep their own civil-from-days copies, and the `engine-bench` data generator its own calendar | P3 | controller, mcp, ui | S | — |
| G38 | Dependencies left behind by `cargo deny` (M11.5, 2026-11-05): `zip` 9 and skrifa / harfrust landed (no advisory ignored); left `colored` (MPL-2.0, test-only); no issue forms; the HTTP test's queued gauge counts a call before it reaches the lock | P3 | repo, opc, render | S–M | — |
| G40 | Auto-recovery and autosave: **done** 2026-11-05 (`feat/auto-recovery`): a journal of the edits since the last save (desktop: per-user folder; server: `--recovery-dir`), offered back when the file is opened again (prompt, File view, status bar), recovery copies for outside inputs, opt-in autosave of PBIP projects; the charts set `--recovery-dir` on a claim of their own and `/metrics` counts the journals (`chore/deploy-followups`); left: a new model never saved is not journaled, view settings are not recovered, autosave saves the active tab only | P2 | engine, mcp, ui | S | — |
| G42 | Report metadata as fields: **done** 2026-11-05 (`feat/refresh-metadata-fields`): `INFO.*` and `INFO.VIEW.*` evaluated with the refresh times, query-only ones refused outside queries, an optional Refresh info table with a `Last refresh` measure; `DateTime.LocalNow()` is the machine's local time on the desktop and in the CLI, UTC on a server unless `--local-offset` (`chore/deploy-followups`); left: measuring the documented rules and columns in Desktop (`tools/info-oracle`) | P2 | dax, engine | S | — |
| G43 | Report text glyphs: **mostly fixed** 2026-11-05 (`fix/render-glyph-fallback`): bundled Noto fallback faces after Selawik (Greek, Cyrillic, currency, superscripts, arrows, math, shapes, box drawing, common emoji); a missing character is drawn as a box and listed by `report.render`; left: CJK not bundled (system fonts or `--font-dir`), emoji monochrome, no per-weight symbols | P2 | render | M (CJK) | — |
| G41 | Editing a visual's fields by hand: **done** 2026-11-05 (`feat/ui-fields-panes`, `feat/ui-filters-pane`): Data, Build and Filters panes, drag and drop, new visual from a field, whole-hierarchy drag, per-visual rename; the Analytics tab landed with G56 (2026-11-18); relative date and time filters and the cards' lock and hide icons landed (M11.13, 2026-11-18), Top N stays visual-only as in Desktop; Filters pane formatting (`page.format_filter_pane`, 2026-11-19; the pane's width not drawn) and card order (`filter.order`, 2026-11-19: drag within a section, A to Z, Z to A, custom); left: readers cannot change unlocked filters for their session, the inferred relative shapes are not checked against Desktop files | P3 | ui, engine | M | — |
| G45 | Editing DAX in a formula bar (M11.14): **done** 2026-11-05 (`feat/ui-formula-bar`): Desktop's formula bar for measures, calculated columns and calculated tables (colours, expand, Enter / Esc, undo, New measure, rename by the name part, autocomplete, signature help, live check, Edit from the Data pane and the diagram, readers read-only); left: calculated tables keep their columns, no commit of invalid DAX, no commit on focus loss, no Format DAX, no function descriptions | P2 | ui, engine | S–M | — |
| G46 | Desktop features missing for parity (gap review 2026-11-05, [target-app-parity.md](target-app-parity.md); rows rescored 2026-11-18, measured by `cargo xtask parity`): authoring 79 of 129 rows done (61%, weighted 78%), app viewer 38 of 56 (68%, weighted 81%); lots 1–10, 13 and 15 of the review landed (M11.16–M11.25; lot 7 without print, lot 9, its Analytics pane with G56), lot 17 in part; biggest holes now: OAuth sign-in and the privacy firewall (SQL Server, Web, OData and SharePoint landed, G68, G69), the Power Query editor's remaining tools (G67) | P1 | ui, engine, render, data | XL (open lots of the top 20 ~170–330 h, estimated) | the lots of the review |
| G47 | Editing interactions by hand (M11.15): **done** 2026-11-06 (`feat/ui-edit-interactions`): Desktop's Edit interactions mode (Visual tab toggle, Filter / Highlight / None icons on every target with only the valid modes, default marked, one rule per click, Esc, live preview, readers kept out), `report.settings` (cross-filter by default, honoured by the viewer; drilling filters other visuals, stored); left: the icons sit inside the visual's corner (Desktop: over the header), groups are neither sources nor targets, no oracle state for the report setting (reader drill since G51; "Apply drill down filters to" is `visual.drill_filter`) | P2 | ui, engine | S | — |
| G51 | Reader drill, matrix expand and collapse, drillthrough and report-page tooltips (M11.19): **done** 2026-11-06 (`feat/viewer-drill`) in the engine (`view.interact` drill_*, matrix_*, drillthrough, tooltip; `view.keep_drill`), the renderer (concatenated labels, matrix +/-, row-header menus) and the app (header icons, right-click entries, Back, tooltip pages); documented, not measured in Desktop; the authoring side since 2026-11-20: `visual.expand` (+/-, Expand and Collapse › Selection, Entire level, All, the header steps) writes the matrix's `expansionStates` while editing, undoable, round-tripping through PBIP and PBIX, and page.html draws the +/- buttons; left: page.html's drill header icons, cross-report drillthrough, summarized drillthrough fields, the Desktop oracle | P1 | engine, render, ui | S for what is left | the interaction oracle's driver for drill clicks |
| G48 | Canvas editing (M11.16): **done** 2026-11-06 (`feat/ui-canvas-editing`): selection of several visuals (Ctrl+click, rubber band, Ctrl+A), drag to move, eight resize handles, smart guides and Grid snap, arrow nudges, align and distribute, layer order of a set, group and ungroup, copy, paste and duplicate across pages and documents (OS clipboard, browser clipboard, in-app fallback), one command per gesture; since 2026-11-19 group-first clicks, Shift resize keeping the aspect ratio, the menu's Paste at the pointer, Cut (`visual.cut`, Ctrl+X) and no empty group after removals; since 2026-11-20 View › Page options (Gridlines, Snap to grid, Lock objects, independent window preferences), View › Page view (`page.set_display_option`, saved with the page) and the status bar's zoom (fit buttons, slider, zoom in and out); left: no Show smart guides switch (the guides are always on, Alt moves freely), the grid is drawn over the page image (not behind the visuals), Lock objects not compared with Desktop (Learn: no move or resize; BIcraft still deletes and pastes), images of pasted image visuals are not carried to another file, bookmarks and sync groups naming the copied visuals are not copied, snapping thresholds not measured; the Selection pane landed with M11.23 | P2 | ui, engine | S | — |
| G50 | PBIX refresh from local sources (M11.18): **done** 2026-11-06 (`feat/pbix-refresh`): `model.refresh` on an open PBIX runs its import partitions in BIcraft's evaluator and writes the new rows into its `DataModel` (refresh state as Desktop's), selected tables and what reads them, the other tables byte for byte, a verified temporary file renamed atomically, memory reserved against the limit; left: Desktop-open check (maintainers' checklist), rows held in memory per table (not streamed), 16.7 M rows per table | P0 | engine, pbix, ui | M (done) | — |
| G52 | Rich content (M11.20): **done** 2026-11-06 (`feat/ui-rich-content`): Insert › Text box with the editor in place (fonts, B/I/U, colour, alignment, lists, links, + Value), Insert › Image stored as a registered resource (dialog on the desktop, workspace files in the browser; bytes checked and decoded, SVG sandboxed), Insert › Buttons, the action editor with button states, Ctrl+click in editing, page background, wallpaper, size and alignment; left: the list key is BIcraft's (not seen in a Desktop file), Q&A actions are written but refused by the viewer (bookmark actions applied since 2026-11-18, G55), button states drawn since 2026-11-20 (fill images, custom icons, glow and shadow per state not drawn), shapes (Insert › Shapes, 2026-11-19) and their text not checked against Desktop, the editor lays out with the bundled faces and one alignment per box | P2 | ui, engine, render | S–M | — |
| G54 | Format visual pane (M11.22, gap review item 9): **done** 2026-11-09 (`feat/format-pane`): the Build pane's Build visual / Format visual sub-tabs, Visual and General cards (title as free text, subtitle, effects, header icons, tooltips, properties; axes, legend, data labels, data colours, card, table, slicer, image cards), search, switches, Reset to default, one command per edit; formatting left the Visual ribbon tab (a Format button opens the tab); the title form's JSON box fixed (free text); per-series and per-value colours and the fx buttons (gradient, rules, field value) done 2026-11-18; fx on titles, subtitles, backgrounds, borders, data and category labels done 2026-11-19; the dialog's data bars, icons, web URL, gradient numbers, empty values, two-condition rules and preview done 2026-11-20; left: fx on axes, legend, gauges and KPIs, rules' Percent | P2 | ui, engine | S | — |
| G55 | Bookmarks and Sync slicers panes (M11.24, M11.25): **done** 2026-11-17: the Bookmarks pane (capture, update, set, remove, group, ungroup, rename a group, move, apply; Data / Display / Current page as Desktop's suppress flags; Desktop's PBIR `bookmark` documents and `bookmarks.json` in `report.resources`) and the Sync slicers pane (`slicer.set_sync` writing `visual.syncGroup`, `slicer.sync_list`); reader bookmarks and navigators **done** 2026-11-18 (`view.interact {action: "bookmark"}`, Bookmark buttons, the bookmark navigator drawn; the page navigator leaves out hidden and tooltip pages); slicer selections captured and restored, navigator styles drawn (2026-11-19); Allow deselection and navigator hover / press states (2026-11-20, [formats/buttons.md](../formats/buttons.md)); left: drill states and cross-highlights in bookmarks, navigator shapes, glow and shadow; sync groups applied by the readers (selections and fields, 2026-11-18) | P2 | ui, engine, view | S | — |
| G33 | Key influencers: a placeholder laid out like Desktop's by default, BIcraft's own badged estimate on request (`view.interact {action: "key_influencers"}`, `report.render {key_influencers}`); left: measures in Explain by, Expand by for a categorical target, counts, the drill into an influencer, the toggle in the app (the snapshot and `view.interact` carry it, no button), a layout comparison | P3 | render, engine, ui | S–M | — |
| G39 | UI control channel (M11.6): **done** 2026-11-05 on the desktop, `bicraft view --control` and `bicraft serve --viewer-control`; left: no synthetic input on purpose, no headless `ui.render`, the Firefox test not in CI | P3 | ui, mcp, view | — | — |
| G49 | Data view, query preview and See records (M11.17): **done** 2026-11-06 (`table.rows`, `query.preview`, `visual.records`; the report, page and visual filters and the slicers applied since 2026-11-18); left: measure-level and multi-table filters listed in `not_applied`, no cross-highlight from other visuals, the first measure's home table; no text or number filters in the header menus | P2 | ui, engine | S–M | — |
| G56 | Analytics: **mostly done** 2026-11-18 (the Visualizations pane's Analytics tab, error bars as `objects.error`, the scatter's ratio line and symmetry shading, all drawn); anomaly detection landed 2026-11-19 (`objects.anomalyDetection`, a Find anomalies card, BIcraft's estimate drawn and in `data.anomalies`); left: error bars with a legend, on stacked or combo columns, anomaly explanations, the `errorRange` and sensitivity shapes unchecked against a Desktop file | P3 | engine, render | S–M | — |
| G53 | Export (M11.21): **done** 2026-11-06 (`report.export_pdf` vector PDF with embedded subsets, `visual.export_data` CSV/XLSX, `report.settings {export_data}`); print (`report.print`), a PDF outline and tags 2026-11-19; left: PDF/A and PDF/UA, CFF faces embedded, Desktop's flattened underlying data and "current layout" export, export from page.html, a black-box comparison | P2 | render, engine, ui | S–M | — |
| G57 | Show items with no data and Show value as are done (M11, `visual.show_items_no_data`, `visual.show_value_as`); Desktop 2.159.1231.0 opens both as BIcraft writes them (2026-11-23) and turns Show items with no data off beside a percent of the grand total (BIcraft now does too, with a warning); left: not compared with a file Desktop saved itself, the matrix subtotal levels list no items with no data, hierarchy-level rows are left out of the written Scope | P2 | report, engine | S | — |
| G58 | Get data and Navigator: **done** 2026-11-18 (source gallery Excel, Text/CSV, JSON, Folder, SQL Server database, Web, OData feed; Navigator with check boxes and preview, `source.navigate`, `source.load` one undo step); left: no other database or online connectors in the gallery, the Navigator's M shapes not compared with Desktop's | P2 | data, ui | S | — |
| G59 | Enter data as an editable grid: **done** 2026-11-18 (`table.enter_data`, `table.entered_data`, typed columns, TSV paste, Edit data from the Data pane); checked in Desktop 2.159.1231.0 (2026-11-23): a table BIcraft wrote loads, an empty text cell `""` and a `null` one both show blank, as two rows; Desktop's Edit data (Create Table dialog) failed on rows holding `null`, and Desktop writes an empty cell as `""`, so BIcraft now writes `""` too (fixed, tested); with that, the dialog opens with every row, and an edit saved by Desktop changes only the payload (plus a `PBI_NavigationStepName` annotation); left: a real Ctrl+V | P3 | ui | S | — |
| G60 | Optimize ribbon (2026-11-18): Pause visuals, Refresh visuals and the optimization presets are commands with buttons (Analyze › Optimize, a banner while paused, File › Options › Query reduction); left: no Optimize tab of its own, no per-visual Refresh in a pending visual's banner, tooltips and formatting not blocked while paused, the slicer and filter Apply buttons are written but BIcraft's slicers and Filters pane do not show them, the legacy key `slowDataSourceSettings` inferred, nothing compared with a Desktop file | P3 | ui, engine | S | — |
| G61 | Model view left (lot 18: the editable diagram and the Properties pane, then the Data / Model pane with the Model explorer, calculation items ordered by drag and the layout tabs `diagram.add` / `diagram.rename` / `diagram.remove`, 2026-11-18; calculation items, hierarchies, roles, cultures, shared expressions and data sources in the Properties pane, the tree's hierarchies and data sources, its search, Add related tables and Remove from layout (`role.set`, `diagram.remove_tables`) done 2026-11-23, their Desktop behaviour unchecked); which diagram Desktop treats as the layout of all tables (BIcraft: ordinal 0), whether it can be deleted and whether a tab switch writes `selectedDiagram` were not checked against Desktop (docs/formats/diagram-layout.md, "Unchecked"); multi-selection and synonyms done 2026-11-20 (`model.set_properties`; Shift+click, Data pane selection and the mixed display are not compared with Desktop, synonym states inferred from Learn); also left: key column, row label and featured table in the pane | P2 | ui, engine | S–M | — |
| G62 | Analyze insights on a data point ("Explain the increase / decrease", "Find where the distribution is different"): nothing in BIcraft; Desktop 2.159.1231.0 still has Analyze in a visual's context menu (seen 2026-11-23, M11.28; the submenu was not opened) | P3 | engine, ui | M | — |
| G63 | Report settings (2026-11-18): `report.settings` authors persistent filters, personalize visuals, cross-report drillthrough, the Filters pane's visibility to readers and "Allow users to change filter types" (File › Options and settings, the pane's eye); left: the service-side settings are written but BIcraft's viewer does not act on them (personalizing, saved reader state, drillthrough from another report, the reader's filter type menu); the absent-key defaults are inferred, not compared with a Desktop file; "Enable search for Filters pane" and the other `settings` keys have no parameter | P3 | engine, ui | S | — |
| G64 | Field and what-if parameters (`parameter.fields`, `parameter.what_if`, 2026-11-18): the model shapes match Desktop's own (Desktop 2.159.1231.0, 2026-11-23); a visual bound to a field parameter carries the role's `fieldParameters` and the parameter's fields as Desktop saves them, and Desktop shows the fields (2026-11-23); the PBIX legacy layout writer does not write them; the what-if slicer draws as a list, not a slider; hierarchies chosen by a field parameter are not modelled | P2 | engine, render | S–M | — |
| G65 | View as roles (`view.interact view_as`, 2026-11-18): a role filter reading another secured table is evaluated without that table's security; one-to-one relationships and the blank row are not checked against the engine; the secured state copies the filtered columns in memory (no large-volume measure); no signed-in user outside View as; the browser app not run live | P2 | engine | S–M | — |
| G66 | Performance analyzer (`perf.*`, 2026-11-18): no render time in the browser (no wasm32 clock); render times are collected after Refresh visuals only, not for view events; the copy-query DAX leaves out measure filters, Top N and the filters BIcraft ignores; the pane was not run in a live browser | P3 | ui, engine | S | — |
| G67 | Power Query editor (lot 12, 2026-11-18); since 2026-11-18 (part 2) the Advanced editor over the whole query (checked by `query.steps`, a text that does not parse is not taken), the column headers' type menu and filter menu (sorts, text or number filters, a value list with check boxes from the first 1000 rows writing `filter_values`), new blank queries, duplicates and references (`query.new`), renames with the drafts that read the query following (`query.rename`) and deletions after a question, committed by Close & Apply in the same undo step (`query.apply {renamed, removed}`), and a question before changes are discarded; since 2026-11-19 a folding indicator (icon and word) on each applied step (`query.folding`) and View native query and Diagnose step on a step's context menu (`query.native`, `query.diagnose`: BIcraft's own time, rows and source requests), the editor passing the connectors the query calls (`query.steps {connectors}`) to its previews; since 2026-11-23 the Transform and Add column tabs and Home's Keep rows and Remove rows menus (38 column operations, row reduction, fill, replace errors, transpose, reverse, move, index, duplicate, merge and conditional columns; `query.apply_step` kinds of `crates/data/src/m/transform_more.rs`), the step settings gear (`query.steps {settings}`, `query.edit_step {settings}`), `#date` / `#datetime` literals in filters and the value list of date columns (`query.preview` `date_kind`), and previews reading the other queries' drafts (`query.preview {queries}`); since 2026-11-23 (part 2) the Scientific, Trigonometry, Information and Duration menus, the rest of Standard, Date and Time, Text between delimiters (79 column operations) and Home › Export results (`query.export`, CSV). Left: the Statistics and Parse menus, count rows, detect data type, convert to list, column from examples, invoke function; the folding indicators are BIcraft's (the whole query up to each step, its own evaluator), not compared with Desktop's; each step is probed anew (a navigation listing is read again per step); Expand asks for typed column names, no query groups, no Enable load (a new query that is not a table fails at Close & Apply, a blank one included), data profiling landed (`query.profile`, View tab; Desktop's statistics per type not compared), the query dependencies view landed (`query.dependencies`; its layout not compared with Desktop's), step names always in English (docs/formats/locales.md records no localized step names, so none are written), a multi-partition table is not reloaded; generated M (the names `Query1`, `Sales (2)`, the value-list `or` / `and` shapes) not compared with Desktop's | P2 | data, ui | M | — |
| G68 | SQL Server connector (lot 11, 2026-11-18): tested only against a scripted fake TDS server (never a real SQL Server or Azure SQL); no Windows or Azure AD authentication; the Navigator's M shape (`schema.item` names, `Source{[Schema,Item]}[Data]`, lowercase GUIDs) not compared with Desktop's; `Sql.Databases` not in the gallery; datetime to the millisecond; options in `IGNORED_OPTIONS` have no effect; privacy levels recorded but not enforced, credentials per URL for web sources (G69) | P1 | data, sqlserver | M | — |
| G69 | Web, OData and SharePoint connectors (lot 11, 2026-11-19/20): tested only against an in-process test server (never a real service or SharePoint site); credentials Basic, Web API key and a supplied bearer token per URL prefix (no OAuth sign-in, no Windows); privacy levels recorded and shown, the Data Privacy Firewall not enforced, levels not saved in a file; no `Web.Page` (HTML tables), no `Xml.Tables`, no binary metadata; OData JSON v4 only (no Atom/XML), no navigation, complex or collection columns, no singletons or functions; text filters not folded; SharePoint version 14 endpoints not used, list record columns (lookups, people) not loadable into a model table; the Navigator's M shapes not compared with Desktop's | P1 | data, webdata, engine | M | — |
| G70 | UI speed tests (2026-11-19, [ui-perf.md](ui-perf.md)): frames and latencies of the test profile only (no release build), CPU side only (no GPU, no OS event loop), the desktop shell only (not the browser); the Model view's diagram, memory, a saved baseline and a random-input soak are not measured; the Power Query preview takes 5.7–9.1 s at 1,000,000 rows | P2 | ui | S–M | — |
| G71 | Visual calculations (`visual.calculation.*`, 2026-11-19): **not checked against the engine** (values computed by hand from the Learn pages); `LOOKUP`, `LOOKUPWITHTOTALS`, `OFFSET`, `INDEX`, `WINDOW`, `RANK`, `ROWNUMBER`, `ORDERBY`/`PARTITIONBY`, `ROWPAGES` walks and sort-by axis order **done** 2026-11-23; `MATCHBY` and `LOOKUP … INFERRED` **done** 2026-11-24 (INFERRED read from the visual matrix's values); left: navigation along `ROWPAGES`; the `queryRef` written is BIcraft's choice; no live preview in the edit window | P2 | engine, dax, ui | M | — |
| G72 | Mobile layout view (2026-11-19): Desktop 2.159.1231.0 opens a project with a phone layout and saves `mobile.json` unchanged apart from CRLF line endings, and its phone canvas shows each visual at its `mobile.json` position and size, 1:1 in CSS pixels, with a title set by `visual.mobile_format` on the phone only (2026-11-23); BIcraft's phone canvas is **aligned on Desktop's (fixed 2026-11-24, maintainers' decision)**: 324 wide, 3600 high while edited, an 18×20 grid (`visual.mobile {snap: true}`, the canvas's gestures); how Desktop rounds onto its grid and whether it grows past 3600 unobserved; override semantics of the other mobile `objects` unchecked; no Auto-create, no remove-all, no appearance filter in Page visuals; fx dialog and image scaling not per phone; no copy, paste or group on the phone canvas | P2 | ui, engine, pbir | S–M | — |
| G73 | Themes and high contrast (2026-11-19): the View › Themes gallery of BIcraft's eight own themes (`theme.set {builtin}`), Customize current theme as the Customize theme dialog (2026-11-20: name and colours, text, visuals, page and Filters pane, Apply as one `theme.customize`; not compared with a Desktop run of the dialog, and it offers the settings listed in Microsoft Learn's page, not every property of the theme schema), the high-contrast UI theme and the view-only high-contrast report palette are **done**; left: the built-in themes not opened in Desktop; the desktop does not detect Windows contrast themes (eframe exposes light and dark only; Home › High contrast instead); the report palette is BIcraft's colour mapping (close hues share a colour, images unchanged), not compared with Power BI's high-contrast rendering; `bicraft render` and the HTML viewer have no high-contrast option; Filters pane formatting and card order **done** 2026-11-19 (`page.format_filter_pane`, `filter.order`, G41) | P2 | ui, render, visuals | S | — |
| G74 | Web viewer regression checks (`cargo xtask webcheck`, M11.27, 2026-11-19, [webcheck.md](webcheck.md)): the HTML viewer only (the egui app at `/app/` is a canvas Craft Anything cannot click, and needs the wasm bundle embedded); gestures sent as the page's `POST /api/interact` (Craft Anything's scripted clicks need Deep mode, never used), only the tabs clicked in the page; no export walkthrough (`bicraft view` has none); baselines per machine (language, colour scheme, window size); Windows only so far | P3 | xtask, view | S | — |
| G75 | Groups and bins (`column.group`, 2026-11-19): list groups and bins (numbers by size or count, dates by years to seconds) are written in the form Desktop 2.159.1231.0 saves, `GroupingDesignState` included, and its Edit groups opens each (2026-11-23); no design state for a list group listing a blank (Desktop's dialog has no such group); no number of bins on dates; no grouping of data points selected on a visual | P2 | engine, ui | S | — |
| G76 | Quick measures (`measure.quick`, 2026-11-19): BIcraft's own DAX templates, not compared with the DAX or results of a quick measure Desktop wrote; Sales from new customers, Correlation coefficient and a fiscal year end for year-to-date **done** 2026-11-24; time intelligence walks an auto date/time table's dates, and on a column with neither that nor a marked date table it warns (no template can find a period's bounds from a column with gaps) | P2 | engine, ui | S | — |
| G80 | Custom visuals (2026-11-19, [formats/pbiviz.md](../formats/pbiviz.md)): `.pbiviz` import (`visual.import_custom`), removal (`visual.remove_custom`), the gallery cells with their icons and the page placeholder are **done**; projects (2026-11-20, M11.30): `visual.scaffold`, `visual.build` (swc, no Node) and `visual.pack` **done**, a packaged visual embedded by BIcraft **drawn by Desktop 2.159.1231.0** with its data and WebAssembly running in its sandbox (2026-11-23), Desktop's own import dialog not tried, no npm packages, LESS, `.tsx` or type checking; **AppSource (Get more visuals) is out of scope**: it needs the network and Microsoft's store (a signed-in service, its terms and its catalog), which BIcraft never reaches; a custom visual's JavaScript is never run (a labelled placeholder with its icon instead; the BIcraft Spec visual is drawn from its spec, G105); legacy layouts refused; the browser uploads at most 5 MB; nothing checked in Desktop's own import dialog | P2 | engine, ui | — (AppSource: out of scope) | — |
| G81 | DAX query view (2026-11-20, 2026-11-23): query tabs, the DAX editor, Run (Ctrl+Enter, F5), the results grid, Update model (`dax.apply_define`), the tabs saved in a PBIP project's `DAXQueries` folder (`dax.set_queries`, [formats/dax-queries.md](../formats/dax-queries.md)), Format query (`dax.format`), Cancel (`dax.cancel`) and squiggles while typing are **done**; left: a PBIX/PBIT keeps the tabs for the session only (no public description of its parts), no Data pane or quick queries, no Comment or Find and replace, Cancel waits for its turn over a remote server from the desktop app; checked in Desktop 2.159.1231.0 (2026-11-23): tabs, default tab and save shape | P2 | ui, engine | S | — |
| G84 | App keyboard navigation (2026-11-20, [desktop.md](desktop.md) "Keyboard navigation"): Ctrl+F6 sections, F6 to the Selection pane, Tab inside a section, modal dialogs that give the focus back, the focus ring, named controls, Alt / F10 key tips on the ribbon, Shift+? (shortcuts list), Shift+F10 context menus and the Model view's panes as sections are **done**; left: the Menu key (egui reads no event for it), keyboard focus on the canvas's visuals, Alt+Shift+1 / 9; not run with Narrator, NVDA or JAWS, F6, Ctrl+F6, Alt and F10 not checked in a browser or against Windows' window-menu handling | P3 | ui | S–M | — |
| G92 | Map visuals (2026-11-20, [formats/maps.md](../formats/maps.md)): bubbles at latitude and longitude or at the countries or major cities a location names, filled maps of countries and shape maps (custom or the built-in World countries (Natural Earth) map, written as an ordinary custom TopoJSON map) drawn offline with cross-filtering on an open basemap of Natural Earth data (2026-11-24, by the maintainers' decision: 1:50m countries, lakes, admin-1 boundaries and city names for regions); **left**: geocoding of places other than countries and Natural Earth's 1,251 populated places (needs Bing / Azure Maps), Desktop's built-in shape maps (Microsoft's map data), filled-map colour saturation by conditional formatting, online map tiles (not done, see the entry), maps from a URL, page.html, a custom map in a legacy PBIX, Color saturation shading set in Colors, map and filled map compared with Desktop (switched off in its security options) | P2 | render, engine, view | M–L | online map service |
| G99 | Gantt visual (2026-11-20, [formats/gantt.md](../formats/gantt.md)): `ganttChart` and its formatting objects (report theme schema 2.159) are catalogued, inserted and formatted; its seven wells come from a wells test against Desktop 2.159.1231.0; evaluated one row per task (by start, at most 1,000) and drawn (2026-11-23): task list with detail columns, collapsible category rows, bars, milestones, progress, the auto-scaled or two-level date axis, gridlines, shaded days, tooltips and cross-filtering; **left**: no scrolling, zoom axis or click to expand/collapse; not compared with Desktop's drawing; how Desktop saves a per-member collapse and `shadingDays` not observed | P3 | render | S | Desktop's Gantt drawing |
| G100 | Excel Power Pivot import (2026-11-20, [formats/powerpivot.md](../formats/powerpivot.md)): `file.open` of `.xlsx`/`.xlsm` imports the data model (tables, columns, calculated columns, hierarchies, relationships, measures with format strings, descriptions and display folders, values) into a new Power BI model saved as PBIX/PBIP; a workbook Excel 16.0.20625 saved from our synthetic tables is a fixture, read with Excel's own DAX results (2026-11-23); **not pursued** (2026-11-23, maintainers' decision: the import is kept as it is, Power Pivot is not developed further; out of scope): calculated columns, hierarchies, hidden objects and KPIs checked only on synthetic workbooks (Excel's object model cannot create them); `metadata.sqlitedb` backups (none seen), connections (the M keeps the source as a comment and errors on refresh), culture and perspectives not read | P2 | powerpivot, engine | S–M | the Power Pivot window (user's screen) |
| G101 | Calibri stand-in (2026-11-20, M11.38, [render.md](render.md) "Calibri"): text in Calibri takes the bundled Carlito subsets (Calibri's advance widths) when Calibri is not installed; **left**: Greek, Cyrillic and Vietnamese text in Calibri falls through to Noto Sans (other widths); no kerning in the subsets; Calibri Light takes the regular face; other Office fonts (Cambria → Caladea…) have no bundled stand-in; widths not measured against Calibri drawn by Desktop | P3 | render | S | — |
| G102 | Broken report references (2026-11-20, M11.39, [mcp.md](mcp.md) "Report rules"): `model.analyze` lists stale fields, queryRefs, selectors, interactions and field parameters with their place and a fix: `report.rebind` to the suggested field of the same kind, else `visual.unbind`, `*.clear_filters` or `report.remove_reference` (drillthrough and tooltip fields, formatting, bookmarks), `visual.fix_query_refs` and `parameter.fix_field` (2026-11-23); **left**: no fix for other properties without a near name, hierarchy levels, stale selectors and dangling interactions; a re-bind that changes the table of a reference written through a shared query alias is refused; a bookmark filter card kept in `filters.byName` is removed whole (2026-11-23); checked in Desktop 2.159.1231.0 on 2026-11-23: a synthetic report repaired by the five fixes (0 findings) opens with every visual drawn and no error mark, the drillthrough page left without fields shows as an ordinary page and the bookmark whose filter card was removed applies without error; a measure bound with another home table is accepted (as `model.usage` resolves it); report-level measures' DAX is checked by `report.validate`, not here; not compared with what Desktop flags when it opens such a report | P2 | engine, ui | M | — |
| G103 | More readers (M11.36, 2026-11-20, [formats/import-sources.md](../formats/import-sources.md)): `.vpax`, `.pbids`, `.pq`/`.m`, `.pqt`, Dataflow Gen2 and the CDM `model.json` open as a new model and are `objects.import` sources; **left**: read from public descriptions only, no file the service or Desktop exported was read (the `.pqt` metadata part name and a real Dataflow export are unverified); no Navigator after a `.pbids` (tables have no columns until their query runs: `table.import` with `replace: true`); `.pbids` dataflow and other protocols refused; a VPAX opens editable (not read-only) and its statistics are only in the `file.open` result, not in `model.storage_stats` | P2 | engine | S | a real export of each kind |
| G104 | Redact secrets (M11.37, 2026-11-20): `file.redact`, `bicraft redact`, File › Export › Redact a copy for sharing; **left**: navigation literals that are not source arguments (`Source{[Name = "db"]}`) are redacted only when the same value was collected elsewhere; with `data`, numbers and dates are kept, calculated tables keep their stored text, M literal data (Enter data) is not replaced; a PBIP copy drops its `.pbi` cache; not tried on a Desktop-saved PBIX (the self-check refuses a copy where a collected value survives, e.g. in a DataMashup part BIcraft does not rewrite) | P2 | engine | S | a Desktop-saved file |
| G105 | Spec visual (M11.32, 2026-11-23, [formats/spec-visual.md](../formats/spec-visual.md)): `visual.set_spec`, `visual.spec_template`, `visual.scaffold {template: spec}`, the BIcraft Spec custom visual (TypeScript built by BIcraft's bundler) and the renderer's drawing of the same layout are **done**; drawn in Power BI Desktop 2.159.1231.0 like `report.render` (combo and a `Date` category on a time scale, 2026-11-23; 1.0.1.0 reopened with the layout fixes, the format pane shows the spec; the spec edited in its Spec (JSON) text area redraws and is saved as the same PBIR literal, which BIcraft reads back; Desktop's save writes a `CustomVisualMetadata` item's name as its path, so BIcraft now names the item after its `.pbiviz.json` file, fixed and tested); the renderer draws the default title Desktop shows above the visual (2026-11-23); since 2026-11-24 (1.1.3.0, 3 more golden cases) its data roles and format pane are named in English and French (`displayNameKey`, `stringResources`, also in `visual.scaffold {template: spec}`) and a date category is written with its format string in labels, the legend, band axes and time ticks of a day or more; **left**: 1.1.3.0's French names and dates not yet seen in Desktop; reports BIcraft wrote before the fix keep a guid-named item until the visual is imported again (the Spec visual is reinstalled by the next `visual.set_spec`); tooltips, selection, cross-filtering, the context menu and keyboard focus of BIcraft's visual runtime (M12.2) seen in Desktop 2.159.1231.0 on 2026-11-24 (the focus kept after a selection since 1.1.2.0); high contrast and the Spec visual's landing page not checked there; no stacked bars, sorting, small multiples or a second y axis; the TypeScript and Rust layouts are compared only where Node is installed; the live viewer's HTML page (`crates/view`) draws it from the renderer's image since 2026-11-24 (G29) | P2 | render, engine | S–M | — |
| G106 | Desktop UI inventory (M11.28, 2026-11-23, Desktop 2.159.1231.0, [standing.md](../standing.md) "Desktop UI inventory"): what the black-box reading found missing or partial, as groups of controls rather than one entry per button: the Power Query editor's Statistics and Parse menus, count rows, detect data type, convert to list, column from examples, invoke function and combine files (its number, date, time, duration and text transforms, index, conditional and duplicate columns, keep and remove rows and Output data landed by 2026-11-23, G67); Analyze on a data point (G62); format, comment and find and replace in the DAX query and TMDL editors; the Model view's card display options; the Options dialog beyond Report settings; **not reached**: the Manage relationships dialog, other visual types' contextual tabs and Format cards, the inside of each Options section, the full connector list (sparklines and the Data format card done 2026-11-23 and checked in Desktop 2.159.1231.0 the same day, the Total row's sparkline 2026-11-24, matrix subtotals' sparklines checked in Desktop and their points placed on the visual's X range the same day: "G106. Sparklines and Data format" below) | P2 | ui, engine | L | — |
| G107 | Pinned corpus (M11.8, 2026-11-23, [corpus.md](../dev/corpus.md)): hosting **decided by the maintainers (2026-11-24)**: the assets of release `corpus-v1` of the project repository (`digorpeptra/BIcraft` since 2026-11-25) (`base_url` set; `cargo xtask corpus fetch` reads it through the GitHub API with `GITHUB_TOKEN`, `GH_TOKEN` or `gh auth token`; `cargo xtask corpus stage` prepares the upload); **left**: the upload itself (a maintainer's, after review), then a `fetch` from a clean folder; the PBIT entry is now Desktop's own export (Power BI Desktop 2.159.1231.0, File › Export › Power BI template, by keyboard, 2026-11-23: the export adds `SecurityBindings` and keeps the description in `Metadata` `FileDescription`; the corpus test and `cargo xtask corpus verify` pass on it); no entry yet with a refreshed PBIP cache, DirectQuery, field parameters, bookmarks or a legacy-layout report | P3 | tests | S | maintainers' hosting decision |
| G108 | M signatures (M11.40, 2026-11-23, [dax-oracle.md](dax-oracle.md) "M signatures"): 414 of 416 catalogue functions (409 at first, 7 added by the Power Query editor's number menus and re-probed) have the counts, parameter names and types Desktop 2.159.1231.0 reports; **left**: `Error.Record`'s `parameters` and `errorCode` and `Splitter.SplitTextByDelimiter`'s `csvStyle` are not evaluated (listed deviations); parameter types are recorded and catalogued but the evaluator does not check arguments against them, and signature help and hover still show names only; 539 library functions of `#shared` are not in BIcraft (`library_only`); `file.save_as {empty_tables}` refused a table whose unsupported source (`#shared`) is reached only through a function called by `List.Transform` (the probe query read `#shared` first to get past it) | P3 | M | S | none |
| G109 | Chart pack, part B (M12.3, 2026-11-23, [formats/chart-pack.md](../formats/chart-pack.md)): BIcraft Org Chart, Venn, Marimekko and Calendar Heatmap (TypeScript on the M12.2 runtime, packaged as `.pbiviz`, drawn by the renderer with twin layouts held by 21 golden cases) are **done**; seen in Power BI Desktop 2.159.1231.0 on 2026-11-24 (drawing, default title, tooltips, selection and cross-filtering, context menu, landing page, French format pane, the org chart's collapse saved in `tree.toggled` and read back; the Venn circle now selects every row of its set, 1.0.1.0; [community-visuals.md](community-visuals.md) Runtime "Seen in Desktop"); since 2026-11-24 (1.0.2.0, both layouts, 9 more golden cases) the org chart's tree is compacted by its subtrees' contours (`tree.compact`, on by default), two Venn sets can be drawn area-proportional (`sets.proportional`), the Marimekko can draw its widest column first and a width axis (`columns.sort`, `columns.widthAxis`), the calendar can draw only the months with data and start weeks on Sunday (`range.months`, `range.sundayFirst`), all four drawn by Desktop 2.159.1231.0 as `bicraft render` draws them and shown in its format pane (2026-11-24); since 2026-11-24 (1.0.3.0) their data roles and format-pane names carry `displayNameKey`s with English and French `stringResources`, and date cells are written with their column's format string (from the dataView on the TypeScript side, from the model in the renderer, both through the same VB-style date rules, 3 more golden cases); seen in Desktop 2.159.1231.0 on 2026-11-24 (1.1.0.0): the roles in French (Id, Id du parent, Étiquette, Valeur; Élément, Ensemble; Catégorie, Série, Valeur; Date, Valeur) and General Date at midnight written `05/01/2026 00:00:00` as Desktop's own table writes it; since 2026-11-24 (org chart and Marimekko 1.3.3.0, 3 more golden cases) the org chart can be drawn left to right (`tree.leftToRight`, format pane EN/FR) and its collapse buttons are clickable in BIcraft (`visual.toggle_node` in the app, the reader's view state in the viewer, G29), and the Marimekko's first six series take colours of their own (`colors.series1`–`series6`) over the look's palette; **left** (2026-11-24): 1.3.3.0 not yet seen in Desktop; names in English and French only; high contrast not checked in Desktop; the org chart has no drag or images, and its compaction packs subtrees to the left (small subtrees between two large ones are not spread evenly); three sets are never area-proportional and four or more are not drawn; the calendar has no week range or fiscal year, and a year block of `range.months` still spans the years between the first and last month; the layouts are compared with the TypeScript only where Node is installed; the live viewer's HTML page (`crates/view`) draws them from the renderer's image since 2026-11-24, with their interactions in the app and the viewer (G29) | P2 | render, engine | M | — |
| G110 | BIcraft chart visuals, first pack part A (M12.3, 2026-11-23, [formats/bicraft-visuals.md](../formats/bicraft-visuals.md)): the histogram, bullet chart, box plot and dumbbell / slope chart, `visual.set_bicraft_visual` (Visual › Type › BIcraft chart), their packages built by BIcraft's bundler and the renderer's same layouts (17 golden cases, the TypeScript compared under Node) are **done**; opened in Power BI Desktop 2.159.1231.0 (2026-11-23, a PBIX written by the tests) the four visuals draw their data with the options saved by BIcraft; their interactions seen there on 2026-11-24 (tooltips, selection, Ctrl+click, cross-filtering both ways, context menu, keyboard, landing page, format pane options saved by Desktop and read back; a box now selects all its rows and the renderer draws the default title, 1.0.1.0); since 2026-11-24 (1.0.2.0, both layouts, 6 more golden cases) the box plot can be horizontal (`box.horizontal`), the bullet chart vertical (`style.vertical`), the histogram cumulative (`bins.cumulative`), and the slope chart moves its labels apart (11 px at least, kept above the axes' bottom; since 2026-11-24 (dumbbell 1.3.1.0, 2 more golden cases) the dumbbell's labels too where their spans meet, and a label moved from its dot gets a thin leader line), all four drawn by Desktop 2.159.1231.0 as `bicraft render` draws them and shown in its format pane (2026-11-24); since 2026-11-24 (1.0.3.0, 5 more golden cases) their data roles and format-pane names are localized (`displayNameKey`, English and French `stringResources`) and date categories are written with their column's format string in labels, axes and tooltips, by a port of BIcraft's VB-style date formatting checked against the Rust over 47 formats, 8 dates and both locales; seen in Desktop 2.159.1231.0 on 2026-11-24 (1.1.0.0): the roles in French (Valeurs, Fréquence; Catégorie, Valeur, Cible, Plages, Maximum; Catégorie, Échantillon, Valeur; Catégorie, Début, Fin) and General Date at midnight written `05/01/2026 00:00:00` as Desktop's own table writes it; **left** (2026-11-24): names in English and French only, and dates in other locales fall back to English; high contrast not checked in Desktop; no notches or violin, no per-row bullet scales, no density histogram, histograms of at most 200 bins and 30,000 distinct values; the dumbbell's labels moved apart and leader lines not yet seen in Desktop; high contrast is tested only through the shared runtime under Node; the TypeScript and Rust layouts are compared only where Node is installed; the live viewer's HTML page (`crates/view`) draws them from the renderer's image since 2026-11-24, with their interactions in the app and the viewer (G29) | P2 | render, engine | M | — |
| G111 | BIcraft visuals built in (M12.4, 2026-11-23, [community-visuals.md](community-visuals.md) "Built in by default"): the registry, the gallery cells (desktop and browser), `visual.add` / `visual.set_type` by name with the package embedded on first use, `report.custom_visuals` `bicraft` and the save dropping unused packages are **done**, and since 2026-11-24 `report.apply` by name and a starting spec for a new Spec visual, and each visual's own icon (pane and package); **left**: the icons, seen in Desktop's pane on 2026-11-24 (light and dark, ten distinct), look soft and faint there (a 20 × 20 PNG upscaled on a scaled screen, slate ink), Desktop not checked on a report whose package was kept at a newer version (a report whose packages were dropped opens cleanly in Desktop 2.159.1231.0, 2026-11-24; the PBIX writer now also removes the dropped packages' `Report/CustomVisuals/` files, which it had left behind) | P3 | engine | S | — |
| G112 | BIcraft visuals outside BIcraft (M12.5, 2026-11-24, [community-visuals.md](community-visuals.md) "Outside BIcraft"): `visual.export_bicraft_visual`, `bicraft visual export` and Insert › Visuals › Export a BIcraft visual write their `.pbiviz`, read back by `visual.import_custom`, and `cargo xtask dist` ships the nine under `visuals/` (**done**; the exported histogram and Venn imported through Desktop 2.159.1231.0's own Import a visual from a file dialog, added to a page with fields and saved, 2026-11-24); **left**: not published to the Power BI service nor uploaded there as an organizational visual (expected to draw when the tenant allows SDK visuals, and to be left out of PowerPoint and PDF exports and email subscriptions, which Microsoft supports for certified visuals only; [community-visuals.md](community-visuals.md) "Outside BIcraft"), not tried on Power BI Report Server; the `dist` step not yet run end to end (release build and WSL); no Marketplace (AppSource) or Microsoft Store submission, by decision | P3 | engine, xtask | S | a Desktop session; a Power BI tenant admin for the organizational upload |
| G113 | BIcraft Sankey (M12.3 addition, 2026-11-24, [formats/chart-pack.md](../formats/chart-pack.md) "Sankey"): the tenth BIcraft visual, one level of weighted links in columns by longest path, cycles left out with a note, format pane EN/FR, runtime interactions, Rust twin (**done**), waypoints for links that skip columns, own ribbon slots, label collisions and narrow-width labels (**done**, 2026-11-24); seen in Power BI Desktop 2.159.1231.0 on 2026-11-24 before the waypoints (drawing, tooltips, selection both ways, menu, keys, French format pane and `links.colorBy`; Ctrl+click on shared rows fixed); the waypoint routing seen in the same Desktop later that day, drawn as `bicraft render` draws it; the labels' unset size now the look's in Power BI too (pack 1.3.2.0, Desktop drew 11 px where the renderer drew 12); **left**: multi-level paths, per-node colours, high contrast not yet seen in Desktop | P3 | engine, render | M | — |
| G114 | BIcraft's look left (M12.3 modern look, 2026-11-24, [formats/visual-look.md](../formats/visual-look.md)): presets, theme colours, decorations, Style card, motion (**done**), second pass: vivid palette, dark-background tokens, card, value chips, calendar filling its frame, Spec Style card (**done**, 2026-11-24); first pass seen in Power BI Desktop 2.159.1231.0 on 2026-11-24 with the interactions with built-in visuals (a custom theme without a base theme now keeps the classic titles); highlight support (**done** in BIcraft, 2026-11-24: nine of the ten declare `supportsHighlight` and draw highlighted parts or dim, chart visuals and pack 1.3.0.0, Spec 1.4.0.0); highlights and the second pass seen in Desktop 2.159.1231.0 on 2026-11-24 (Edit interactions offers Highlight, drawings as `bicraft render`; a visual without a measure field now stays unchanged, as in Desktop); **left**: under a dark theme Desktop keeps the page and containers white where `bicraft render` paints them dark, the Spec combo template's legend names, high contrast and reduced motion not seen in Desktop; value-range colours of the Spec visual and the calendar's explicit colours stay as set | P3 | engine, render | S | a Desktop session |
| G115 | BIcraft Scatter+ (M12.3 addition, 2026-11-24, [formats/chart-pack.md](../formats/chart-pack.md) "Scatter+"): every point up to 10,000 with a note past it, hexagonal density view above a threshold, marginal histograms or box strips, filled and bordered markers with size and colour roles, trend line with R², quadrants at averages or values with labels and shares, labels on the top or the selected points, format pane EN/FR, highlights, interactions, Rust twin (**done**); **left**: not seen in Power BI Desktop; BIcraft's renderer draws no labels in the `selected` mode (its input carries no selection yet); one trend line over all points (none per legend group); density cells coloured by count only, in the first colour; rows past 10,000 are left out, not drawn as density; points with the same details value are one point (aggregated by the data view); the cap note groups digits the English way in French too | P3 | engine, render | M | a Desktop session |
| G116 | BIcraft Line / Area+ (M12.3 addition, 2026-11-24, [formats/chart-pack.md](../formats/chart-pack.md) "Line / Area+"): band between two measures coloured by which is above, threshold shading, area formatted apart, labels on all, the last or the extreme points, line colours by series, emphasis or rule, a continuous date axis (twin of the renderer's time axis), a dashed forecast stretch from a date or today, series names at line ends, format pane EN/FR, highlights, interactions, Rust twin (**done**); **left**: not seen in Power BI Desktop; one rule (no list of rules) and one threshold; no stacked areas; per-series colours only from the look's palette (no colour per series in the format pane); the date axis labels use estimated text widths; with more than 3,000 points a click selects a whole series | P3 | engine, render | M | a Desktop session |
| G117 | BIcraft Waterfall+ (M12.3 addition, 2026-11-24, [formats/waterfall-gauge.md](../formats/waterfall-gauge.md)): horizontal or vertical, subtotals by group, flag or every N, colours by sign, step or rule, several measures, a target with its variance, labels and connectors, look, highlights, format pane EN/FR, interactions, Rust twin (**done**); **left**: not seen in Desktop, several measures summed (non-additive measures wrong), no breakdown, multi-measure steps and totals select nothing | P3 | engine, render | S | a Desktop session |
| G118 | BIcraft Gauge / KPI+ (M12.3 addition, 2026-11-24, [formats/waterfall-gauge.md](../formats/waterfall-gauge.md)): arc, bullet and KPI card, free bands from roles or the format pane, a target and three thresholds, variance vs target or previous, sparkline from a trend field, the field's format, look, highlights, format pane EN/FR, interactions, Rust twin (**done**); **left**: not seen in Desktop, one value per visual, no threshold ticks or needle on the arc, no sparkline axis | P3 | engine, render | S | a Desktop session |

## P0: blocks a common workflow

### G848. A column made of one or two others, then grouped, filtered or counted (2026-12-26, closed 2026-12-31)

- **What.** Third point of [G833](#g833-what-the-added-forms-of-questions-showed-of-the-engine-2026-12-26-closed-2026-12-31): `LEFT`, `UPPER`, a piece between two marks, `HOUR` of a column, then `GROUPBY`, sent each row to the evaluator.
- **Done (2026-12-26, branch `claude/texts-and-moments-computed-once`, [storage-engine.md](storage-engine.md#columns-made-of-an-expression-preview_eval_ofoners-preview_eval_maders-preview_eval_currentgrouprs-2026-12-26-g848)).** Computed once for each
  value of the column on every core, numbered as a loaded column is, and read by its codes by `GROUPBY`, `DISTINCT`, `SUMMARIZE`, `FILTER` and `TOPN`. Which functions are taken, and which stay row by row, is listed there.
- **Measured** on BIcraft alone, 4 threads, 10 M rows, cold evaluations, the engine of `lead-merge-1225c` (9b722c2a) before and with this change after, every answer the same. Fifteen questions of five drawn models on seed
  205210, drawn after the build: 79.2 → 4.3 s (`events` 9.9 → 0.4, `freight` 18.7 → 0.8, `captures` over 30, stopped, → 2.1, `sensors` 4.5 → 0.2, `members` 16.1 → 0.8). Real data: a register of satellite scenes (9.6 M rows), ten questions
  91.8 → 5.4 s, one of them stopped at 30 s before; flights (336,000 rows), five questions 0.31 → 0.014 s. Eleven ways to write the same on `events`: 32.1 → 7.2 s, 5.5 of them the question of G849, which is not faster. On one thread: `events`
  11.6 → 1.1, `freight` 19.3 → 2.8, flights 0.29 → 0.018. The 150 older questions of the five models, by turns: 2.56 → 2.46 s on 4 threads, 10.3 → 10.7 on one, within the 17 % the same program differs from itself by on this machine.
- **Checked.** `columns_made_of_one_match_the_general_evaluator` draws expressions, tables, groupings, conditions and first rows, in three languages, against the evaluator without the storage engine, with the path turned off, and on one thread.
- **Closed (2026-12-31).** By the plan by blocks, the default since 2026-12-28, a grouping by computed columns is one pass over the rows, whatever the functions ([batch-evaluation.md](batch-evaluation.md)): the first and the third points below were of the former evaluator. The second was tried and gains nothing.
- **What was left.**
  - The rows of the source are listed and their codes written out (40 MB a column at 10 M rows) before they are grouped. A grouped scan that reads the numbers of the answers through the column's own codes would do without. M.
  - *(Tried on 2026-12-31, left out.)* Texts of the file written out after they were read once, not twice: sixty first, second and third answers of two models of 5 M rows are level (`events` 4.19 → 4.17 s, 491 → 536 ms, 376 → 377).
  - An expression of three columns, of a column held as values (a measure's result), `REPT`, `DATE`, `TIME`, `MOD`, `REPLACE`, `IFERROR`, `UNICODE`. S each.
- **Not measured.** Windows, macOS, a model calculated column at size, several askers.
- **Where.** `crates/engine/src/preview_eval_ofone.rs`, `preview_eval_made.rs`, `preview_eval_currentgroup.rs`, `preview_eval_topn.rs` (`first_held`).
- **Effort.** Given at each point (estimated). **Priority.** P2.

### G850. The app's table visual over more rows than are kept whole: what is left (2026-12-26, closed 2026-12-31)

- **What.** A table visual of columns alone with more than 5,000,000 combinations keeps its first 100,000 rows; a window past them reads every row of the table again on one thread, up to
  row 1,000,000, where it stops and says so. On a drawn model of 10 M rows (`events`, Linux, 4 threads, one run): 2 s for the first window, then 0 to 1 ms up to row 100,000, 0.5 to 0.7 s for
  each window past it.
- **Done (2026-12-26).** Such a table was refused ("more than 20000 combinations of grouping values to evaluate") as soon as a column read from a file had blanks: the
  file's blank has a code of its own, which was taken for a tie with the blank no row has. The two are one now.
- **Done (2026-12-28, branch `claude/table-measures`).** A window past row 100,000 is found by its keys (`preview_window_rows.rs`): the rows are told by the ranks of their values, cut in parts by the first of them, the different ones of
  each part counted once and kept while the table is looked at. The first deep window of a table counts them, the others sort one part; row 1,000,000 is no end any more ([storage-engine.md](storage-engine.md)). With measures beside the columns, by the
  plan by blocks: 16,000,000 rows are kept whole instead of 5,000,000, in 18 bytes a value, so a table of 10,000,000 facts with three measures is sorted once (13.9 s for its first window, 2.0 GB) and each other window comes at once; at 3,000,000 rows the
  first window takes 1.96 s instead of 2.95.
- **Left.** An export of such a table computes it again (its first rows are another lot's). With measures, rows past 16,000,000 by the plan by blocks, 5,000,000 with it off, are not kept, and the windows stop at row 1,000,000 as before. S (estimated) for the export.
- **Where.** `Eval::window_rows` (`crates/engine/src/preview_window_rows.rs`); `Eval::top_rows` and `first_rows` in `crates/engine/src/preview.rs`, `own_window` beside them.
- **Priority.** P2: who scrolls so far in a table is rare, and the Data view, sorted once, gives any page in a few milliseconds.
- **Done (2026-12-31, branch `claude/long-tables`).** With measures too, a window past the rows kept is found without the rows before it, wherever it is, row 1,000,000 included: where the rows of the facts tell how many rows the table has ([The first rows of a table on a page](batch-evaluation.md#the-first-rows-of-a-table-on-a-page)), those before the window are
  counted, not made. Test: `a_window_far_down_does_not_make_the_rows_before_it` (121 rows made for a window of 20 at row 100 before, 30 at most now). A table whose rows are not told so (a value of other days, a value that may be blank) still stops at row 1,000,000 past 16,000,000 rows and says so.
- **Exports**: they make their first rows alone since 2026-12-29 ([G1114](../gaps-open.md#g1114-exporting-the-data-behind-a-visual-what-is-left-2026-12-29)).

### G1078. The lines that were slower than in 0.15.2: what is left (2026-12-29, closed 2026-12-31)

- **What.** What a user of 0.16.0 waited for longer than one of 0.15.2 ([G1028](../gaps-open.md#g1028-0160-beside-0152-as-a-user-meets-it-what-is-left-2026-12-28)), on four unlike models of 1 and 10 million rows, one of them drawn after the build; the times are in [since-0-15-2.md](../releases/since-0-15-2.md).
- **Done (2026-12-29, branch `claude/slower-lines-016`, on `lead-merge-1225c` at 55b17710).** 16 lines of 136 slower by a tenth and 50 ms on the base, 1 now; the eight sessions 200 s before, 130 s now, 255 for 0.15.2 (sums of the medians). Every answer the same, the exported files byte for byte.
  - **An expression of several columns of a row** is asked of the store whole where it names a unit (`DATEDIFF(…, DAY)`: the word was taken for something else than a value of the row) or has variables of its own (`of_the_row`, `preview_eval_batch_expressions.rs`): one reading of the rows for three. A slicer 0.51 s in 0.15.2, 1.24 before, 0.41 now on 10 million rows.
  - **Its cells are kept** for the next question that asks them, as those of the scans of columns are: each edit elsewhere computed them again (up to 65,536 cells, with the small tables that are kept).
  - **The first rows of a table over several tables** (`Met`, `preview_eval_first.rs`): the rows behind the values are counted by the first column of the order, the combinations of its first values are listed alone, and the cells are evaluated under the filter of these values where each value is made of the cell's own rows (`of_own_rows`). Only where that
    filter reaches no other table of the grouping, else it hides some of its members (found by the drawn tables: months of a bridge).
  - **How many rows a table has without their values** (`first_counted`, `shown_cells`): the combinations that the facts hold, where a value counts rows or adds up a column without blanks. Within what is evaluated at once (5 million), an export and an opened page make their first rows alone and tell the same number. Past it, the first
    262,144 rows say that there are surely more (`far_past`): the numbers of all took 600 MB of what is kept.
- **Left.**
  - **The first scroll of a long table within 5 million rows** makes what the opening used to: 0.11 s in 0.15.2, 0.12 before, 0.19 now on 1 million rows of sales, for 0.24 s less at each opening and 0.31 at each edit. Its time is shared by the list, the two sums and the order, all on every core already. To try: windows near the top from the first rows, the whole made once nothing else is asked. M.
    On two files made on 2026-12-29 for the notes: 0.10 → 0.17 s and 0.12 → 0.28 s, for openings 0.18 and 0.29 s shorter.
  - A table whose values read other rows (`CALCULATE(…, ALL(…))`), or may be blank with rows, is evaluated whole within the 5 million, and its cells read all the rows past them. S to M.
  - Done since: a grouping whose tables filter each other is listed from its first values ([G1176](../gaps-open.md#g1176-long-tables-that-0160-refused-and-0152-shows-what-is-left-2026-12-29)).
- **Not tried.** Windows, macOS, the desktop window, a database, several readers. The page shown at once on opening was not timed again.
- **Harness.** `bicraft-cli mcp --view`, driven by a script that is not kept: commands by the standard input, the end of a wait read from the snapshot (no visual with `data: null`).
- **Priority.** P3.
- **Done (2026-12-31, branch `claude/long-tables`; [The first rows of a table on a page](batch-evaluation.md#the-first-rows-of-a-table-on-a-page)).**
  - **The first scroll** is cut from the first 8,000 rows, made once without the others: over 10 million sales by day, customer and product, 0.03 to 0.25 s for the next thousand rows, where making every row took 0.4 to 5.4 s.
  - **Values of other rows** (a share), sums made row by row, a distinct count and a column with blanks no longer keep a table from being counted without its values, and their first cells read the rows of the first values alone. A table whose only values are ratios, or conditions without another result, is still made whole within the limit: which of its rows show is not told by the facts.
  - Tests seen failing without it: `the_first_scroll_of_a_long_table_does_not_make_every_row`, `a_table_is_counted_beside_values_of_other_rows_and_blanks`, `what_the_rows_of_a_cell_make_reads_those_of_the_first_values_alone`.

### G725. CSV files and files put together: what is left (2026-12-24, closed 2026-12-31)

- **Closed** (2026-12-31, lot `columnar-files-fast`). Texts that seldom come back are no longer hashed and copied one by one as they are read: the pieces of a
  column whose texts are nearly all different wait as they were read and are numbered together, on every thread, once the rows are there
  (`crates/vertipaq/src/growing.rs`, `textpool.rs`). Measured on 4 cores: 4,000,000 rows of two such texts and a number, a CSV file of 206 MB, are read in 0.21 s
  and numbered in 0.26 s more; the same rows in Parquet, 0.13 and 0.25. The first answer from a `.pbix` is in [G776](../gaps-open.md#g776-the-first-answer-from-a-file-what-is-left-2026-12-24).
- **Gap.** One thread counted the quotes of the file byte by byte for all the others; a query that chose columns, or
  put files together with `Table.Combine`, was evaluated with a value per cell.
- **Done** (2026-12-24, branch `claude/twice-as-fast-loading`,
  [data-sources.md](../formats/data-sources.md#fast-csv-loading)). Quotes are counted many at once; columns not
  kept are passed over together; files of the same columns are read one after the other
  (`crates/data/src/m/fastcombine.rs`); numbers of 16 to 19 digits are no longer parsed a second time. Measured on
  1 M rows, four threads: as before to 1.5 times faster, 10 times for eight files put together, 11 times when three
  columns of fourteen are kept.
- **Done** (2026-12-29, branch `claude/power-query-streamed`). The files of *Combine files* and the queries `Table.Combine` puts together, whatever their columns, are read
  several at a time and go through the steps after them a piece at a time, none of the tables held whole; an error in a file names it
  ([data-sources.md](../formats/data-sources.md#tables-read-in-pieces)). What is left of it is in
  [G1074](../gaps-open.md#g1074-queries-of-large-files-evaluated-a-piece-at-a-time-what-is-left-2026-12-29).
- **Left.**
  - Texts that seldom come back cost most: a hash and a copy for each.
  - The first answer from a `.pbix`: half of the time goes to decompressing the columns (XPress9), the rest to
    opening the file and its metadata ([G776](../gaps-open.md#g776-the-first-answer-from-a-file-what-is-left-2026-12-24)).
    Not changed here.
- **Effort.** M.

### G834. Loading into memory: what is left (2026-12-26, closed 2026-12-31)

- **Closed (2026-12-31, lot `columnar-files-fast`).** (4) The rows of a query evaluated whole (a sort, a pivot, a replacement of values) are kept by the import as the others are: the first question reads no file again. (5) A table that came, went or changed leaves the loaded
  rows of the others, but of those whose query names it: each is known by its own query, what it names and the options (`read_rows::reads`, `State::keep_same_tables`). Not so while the session holds rows of a database, which one number tells apart.
  (3) went with G927, and small row groups (2) are told with the rest of the reading of Parquet in [G774](../gaps-open.md#g774-a-parquet-file-of-ten-million-rows-what-is-left-2026-12-24). Tests, both seen failing with the change undone:
  `rows_an_import_was_given_whole_are_kept`, `another_import_leaves_the_rows_a_question_loaded`.
- **Done (2026-12-26, branch `claude/loading-first`).** From the command that imports the tables to the first answer, 10 M rows, release builds taken by turns, 4 threads,
  before → after: sixteen drawn models of a seed taken after the build, 22.2 to 24.4 s → 16.6 to 17.5, one of 68 columns being 5 of them; the sixteen of a known seed 49.0 → 31.8 (one run each, the machine busy); real satellite scenes 3.0 → 2.1.
  On one thread, six of the models: 17.1 → 14.6. The questions after it are level, the largest peak too (4.7 GB, the 68 columns; scenes 3.9 → 3.6). A renaming over 10 M rows: 2.1 → 0.2 s, and 10 M texts were refused with
  one, which load now. The columns written to a file are the same to the byte: seventeen tables, compared by a hash of all their parts.
- **Where the time goes.** The large table of fourteen of those models, added up (`load_bench query` and `asked`, 4 threads): 5.9 s to read the file, decompress and decode it and make its dictionaries one, 4.3 s to number the rows
  and hold them for the evaluator, 10.2 in all. All four processors are at work nearly all the time, so what is left is the work for each row and not waiting. The profile has no
  single point left: the largest is numbers looked for in an index (14 % on the table of 68 columns), then copies and memory the system gives (10 %), the decompression (3 to 7 %) and the checks that texts are UTF-8 (6 %).
  A load that numbered nothing would take the 5.9 s: that is the least this machine allows with the reader as it is.
- **Left.** (1) Done since: a column is numbered when a question first reads it, no longer before the first answer
  ([G927](../gaps-open.md#g927-an-imported-column-made-ready-when-a-question-reads-it-what-is-left-2026-12-27)). (2) Row groups of 8 to 16 MB are read one a thread; for a table of many columns and small row groups, one team a group was not tried. S.
  (3) A column of texts read once for a sum or a count is numbered all the same. M. (4) A query the readers do not take by columns, a replacement of values before a type of number for one, gives its rows whole, and the import does not keep them: the first question reads the file again. S. (5) Importing another table lets go of what was loaded of the earlier ones when it was asked about in between. S.
- **Not measured.** Windows, macOS, more than 4 threads, disks slower than the page cache.
- **Where.** `crates/vertipaq/src/growing.rs`, `coded.rs`, `codes.rs`, `numpool.rs`; `crates/data/src/m/fastparquet.rs`, `parquetwork.rs`; `crates/engine/src/preview_store.rs`, `read_rows.rs`.
- **Effort.** Given at each point (estimated). **Priority.** P2.

### G811. BICRAFT_SCAN_THREADS does not hold the loading of data (2026-12-25, closed 2026-12-31)

- **Closed (2026-12-31, lot `columnar-files-fast`).** `bicraft_env::threads::processors` says how many threads work together, and the readers of Parquet, CSV, `.pbix`, DuckDB, TMDL and PBIR files, the packages written, the compression, a
  refresh's tables, PostgreSQL's connections and the scans all ask it. Five files loaded with `BICRAFT_SCAN_THREADS=1` on four processors keep 0.90 to 0.99 of one at work, 3.5 to 3.8 before; left alone they take the time they did.
  `every_reader_and_writer_asks_one_place_for_its_threads` reads the sources of every crate: seen failing with one of them asking the system.
- **What.** Told 1 thread on a machine where it sees 4 processors, BIcraft answers with one thread, and loads with more: 2.2 processors at work on average while 45 M rows are imported from Parquet, 1.9 while the
  first question reads the `.pbix`. The readers of Parquet, CSV, `.pbix` (XPress9) and DuckDB files, among others, ask the system how many processors there are.
- **Who sees it.** Somebody who sets the variable to leave processors to other programs. A limit the system knows (a container's quota, `taskset`) does hold them.
- **Left.** One place that says how many threads, asked by all of them; or the name and the documentation say that the setting is for answers alone. S to M.
- **Where.** `crates/parquet/src/lib.rs`, `crates/data/src/csvscan.rs`, `crates/xpress9/src/dec_par.rs`, `crates/duckdb/src/table.rs`, `crates/engine/src/refresh_parallel.rs`, `crates/scan/src/pool.rs` (`process_threads`).
- **Effort.** S to M (estimated). **Priority.** P3.

### G1004. What another program changed in the database of a DirectQuery table is not seen (2026-12-28, closed 2026-12-31)

- **What.** What a session reads of a DirectQuery table is kept until something the user does: the rows, the groups of a visual, the distinct values and keys, the types of the columns, whether the source folds a query, and with the rows
  what the evaluation learnt of each column. Unless the session gives it an age, no time ends it, and somebody else's new rows are not seen. The same with the plan by blocks and without.
- **How a user asks for fresh rows.** `model.refresh` (Refresh), `view.set_direct_query` with the same connectors, a change of a query of the model, or closing the file; since the lot below, `max_age_seconds` of `view.set_direct_query`.
- **Done (2026-12-28, branch `claude/direct-query-plan`).** The rule of the maintainer: a change of a query or of the settings of a source counts as a refresh. It did not for two of them:
  - **The settings of a source**: credentials, signing in or out, privacy level, the firewall's switch, the proxy (`direct_query::changes_sources`). Another account went on being shown the rows of the one before.
  - **A query put back as it was**: what the first text had brought back was still kept, older than what the second had shown.

  Test `a_changed_source_is_read_again_when_asked_or_when_its_settings_change`: the fake database changes before each of seven acts, by either evaluator; seen failing without each of the two corrections.
- **Done (2026-12-28, branch `claude/direct-query-plan-2`).**
  - **An age, told.** Each answer that read a source says when: `direct_query.read_at`, the oldest, and one for each table; the status bar says it beside the page's note.
  - **An age, chosen.** `view.set_direct_query {max_age_seconds}`, 0 to a day, 0 unless asked for: what is kept longer is read again by the next command, all of it, as a refresh does. Test `rows_older_than_the_session_allows_are_read_again`.
  - **A source that failed is asked again** by the first command 30 s after the network failed it (before it answers or half way through its rows, none of which is shown); what other tables gave stays. Until then its error is told at once: a network that is down
    would make each visual wait. Credentials that were refused are not tried again: an account may be locked for it. Test `a_source_the_network_failed_is_asked_again`.
- **Effort.** Given at each (estimated). **Priority.** P2: figures that look live and are of this morning.
- **Done (2026-12-31, branch `claude/server-for-a-team`), what was left.**
  - `report.live_refresh {seconds, page?}` keeps with the report how old its live values may be, and how often a page asks its sources again by itself while it is shown
    (`BIcraft_LiveRefresh`, an annotation of BIcraft's; Desktop's own card is followed where it says an interval, and never written). The window, `view` and a server's pages do it, once for all who look.
  - A server's questions look at the age, and ask a source that failed again. Whoever may read the report causes it; only its editors choose the age.
  - A sign-in in the browser that ends reads the sources again; a source that did not answer in its five minutes is asked again five minutes later.
  - Values read again are no edit: `expected_revision` holds (`Session::same_edits`).
  - Tests: `a_page_and_a_report_say_how_fresh_their_live_values_are`, `a_sign_in_that_ends_reads_the_sources_again`, `live_refresh_tests.rs`, `a_page_and_a_question_ask_a_live_source_again` (over HTTP).
- **What stays as it is.** Two visuals of a page may show two moments of a database that changes between their statements, as Desktop's do. A refresh when a measure changes, and how Desktop writes its interval: [G1385](../gaps-open.md#g1385-a-page-that-refreshes-by-itself-what-is-left-2026-12-31).

### G1066. A long question beside an editor's command: what is left (2026-12-29, closed 2026-12-31)

- **What.** On a server, a command (an edit, a save, a refresh) waited for the questions that were running, and whoever came after it waited behind it: a reader's question of two minutes and one edit stopped a whole report for two minutes.
- **Done (2026-12-29, branch `claude/server-on-plan`; [web-deployment.md](../dev/web-deployment.md#concurrency-on-one-workspace)).** A command that has waited 250 ms takes the session from the readers' questions, which begin again on the saved copy, once; readers who come meanwhile read that
  copy. On 5 M rows, beside a question of 3 to 5 s: an edit answered in 3.8 → 0.3 s, a refresh in 4.0 → 0.35 s (refused, its source being outside the workspace), a short question of two readers behind them in 3.7 to 4.5 → 0.06 to 0.25 s (one run of each). A command whose client has left waits no more: before, it stopped everybody until its turn came.
- **Checked.** `a_long_question_holds_neither_a_command_nor_the_others` (over HTTP) and `a_command_does_not_wait_for_the_reads_that_can_give_way`; fifty readers for 61 minutes (2026-12-29), 1,424 changes meanwhile and 16,484 readers who left before their answer: 490,314 answers judged, none unlike the one given alone, no hidden name, no request refused or failed; the longest step 2.0 s on a machine busy with builds and tests; the memory held level from the twentieth minute on (1.5 GB, medians of ten minutes). (`cargo xtask readers mixed`; the server was this branch with `claude/many-readers-plan`.)
- **Where.** `crates/mcp/src/http/rwgate.rs` (`PATIENCE`), `readview.rs` (`Way`), `crates/mcp/src/http.rs` (`reader_exec`); `cargo xtask readers mixed`.
- **Priority.** P3.
- **Done (2026-12-31, branch `claude/server-for-a-team`), what was left** ([web-deployment.md](../dev/web-deployment.md#concurrency-on-one-workspace)).
  - An editor's long question gives way too, and goes on on a session of its own, made of the saved file and the unsaved edits: it answers what the session said when it was asked (`beside.rs`). One at a time for each workspace; not where rows are in no file, a source is asked live or the memory is short.
  - The drawing of a reader's page and their exports give way as their questions do; an upload over the open file and a deletion ask for it too, and the questions wait for the new file.
  - Tests: `a_long_question_holds_neither_a_command_nor_the_others` (its editor's half was the contrary before), `a_question_beside_the_session_answers_what_it_was_asked_of`.
- **What stays as it is.** A question that gives way starts again from nothing, and its time with it, once only.

### G879. A question that waits for another thread is not stopped by its time limit (2026-12-26, closed 2026-12-31)

- **What.** The time a question has and a caller who leaves are looked at between two steps of its own thread (`Engine::tick`, `deadline::check`). A thread that waits for a `OnceLock`, a lock or the end of a loop looks at neither: had G863
  happened, the question would have stayed for ever past its 30 seconds and past `--max-command-time`, with its team of workers, and with it the questions that wait for the state it holds. Read in the code, not
  seen on a server. G863's rule takes away the known way to get there; nothing stops the next one.
- **Why it is not a line to add.** A loop's tasks borrow what its caller owns, so safe Rust does not let the caller leave before they end; and the standard `OnceLock` has no wait with a limit.
- **Checked (2026-12-28, branch `claude/seams`).** Of the stops the engine does look at: 96 random questions, four ways each, stopped at any of the moments it looks at the clock, by its time or by its caller, at any look inside a loop, or held to a small cap of memory, on 1, 2, 3 and 7 threads, wherever the loops are cut. Each says so in the words of that stop, keeps no byte reserved, and
  the session then answers it as before (`a_question_stopped_anywhere_says_so_and_leaves_nothing_behind`). A thread that waits for another is still not one of these moments.
- **Where.** `crates/scan/src/pool.rs` (`by_turns`, `Once`), `crates/engine/src/preview_eval.rs` (`tick`), `server_limits.rs`.
- **Effort.** M (estimated). **Priority.** P3.
- **Done (2026-12-31, branch `claude/server-for-a-team`).** Whoever waits for a value another thread makes looks at the clock and at its caller every 20 ms (`Once::once`: the cells being filled are listed, for the standard cell has no wait with a limit); when the maker
  leaves or fails, one of those who wait makes it. And 30 s after the time of a read is over, the server answers for it from the thread that watches its connection, and says in its log which command holds a place (`overdue.rs`).
  Tests: `who_waits_for_a_value_leaves_when_told_to_stop`, `a_read_that_never_ends_is_answered_for`.
- **What stays as it is.** A thread that never comes back keeps its place on the session, and an edit is not answered for: it may still be done.

### G1014. A theme changed in the session may leave a table the answer it had (2026-12-28, closed 2026-12-31)

- **What.** Whether a table shows its total row, or a matrix its subtotals, can come from the report's theme, and decides whether an error of that total is the visual's (`totals_shown` in `crates/engine/src/preview.rs`). The key of an answer held in memory
  (`visual_hash` in `report_data`) has the visual and not the theme. So when `theme.set_visual_style` turns the total row on in the session, a table whose total is an error would go on showing its rows, and the other way round the error.
- **Known.** Read in the code while the same was corrected in what is kept between two openings ([G985](#g985-a-page-read-without-a-second-click-is-kept-without-its-values-2026-12-28-closed-2026-12-28)), where a test shows it; not run within one session.
- **Left.** A test within one session, then the theme's say on the totals in the key. S (estimated).
- **Priority.** P3: only a measure whose total is an error, and until the next change of the data.
- **Closed 2026-12-31, branch `claude/dax-answers-left`.** What the theme says of the totals, and of the number of a donut, which has one under a Fluent 2 theme alone, is part of the key of an answer: of the page's, of a window of its rows and of See records'
  (`Themed` in `crates/engine/src/preview.rs`). Test `a_theme_that_shows_the_totals_is_another_question` (`tests/report/theme_edit_tests.rs`): without it the table kept its rows after its total became an error, and the error after.

### G1158. `ALL` of a table in `SUMMARIZE` leaves the filters set around it, in the plan by blocks (2026-12-29, closed 2026-12-31)

- **What.** In a value of `SUMMARIZE` over a model table, the plan leaves out a `CALCULATE(…, ALL(Prod))` as if it freed nothing (the rows of the group filter the keys that lead to `Prod`). It does free something when a filter on `Prod`, or on a table it leads to, is set inside the value or by a row around it: `SUMMARIZE(Sales, Cal[Year], "a", CALCULATE([Share], Cat[Rank] > 1))` and
  `ADDCOLUMNS(VALUES(Prod[Id]), "a", SUMX(SUMMARIZE(Sales, Sales[Paid], "b", [Share]), [b]))`, where `[Share]` is `DIVIDE([Units], CALCULATE([Units], ALL(Prod)))`, give a share of 1; the general evaluator gives the share of all products. No `ALLSELECTED` is needed.
- **Evidence.** Seeds 5101, 5102, 8401 and 8402 of `what_allselected_goes_back_to_*` at 960 cases (`5101012` query 12 and `8402016` query 20, under roles; `5102007` query 4; `8401012` query 6), 1 question of 960 for each; the same figures with the engine before that lot. What Power BI Desktop gives was not asked.
- **What to do.** `keep_what_is_freed` (`crates/engine/src/preview_eval_batch_grouped.rs`) may leave the `CALCULATE` out only where no filter on what it frees is set between the group and it, and no row around is turned into one; otherwise the group's rows are the filter (`level_of_rows`). S (estimated).
- **Priority.** P2: a wrong figure that nothing says, in a form that visuals do not write.
- **Corrected (2026-12-31, branch `claude/wrong-answers-dax`).** `keep_what_is_freed` (`crates/engine/src/preview_eval_batch_grouped.rs`) leaves such a `CALCULATE` out only where nothing between the group and it may filter another table: an argument
  (`CALCULATE([Share], Cat[Rank] > 1)`), or a row around that becomes a filter. Elsewhere the group's rows are the filter, as in the general evaluator. The page of [`ALL`](https://learn.microsoft.com/dax/all-function-dax) says the rule: it clears the filters on the table it names, whoever set them.
- **Tests, seen failing**: `share-of-all-under-a-filter-in-summarize` of `tests/documented/questions.json` (`share-of-all-under-a-row-in-summarize` beside it was right before), and the family "a share of all in SUMMARIZE" of `preview_eval_batch_corrected_tests.rs`, drawn at random with and without roles.

### G1057. A column of a table made in a question holds values of two number types (2026-12-29, closed 2026-12-31)

- **What.** `{CURRENCY(3), 2}` has one column, a Currency: "numbers widen" ([dax-functions.md](../formats/dax-functions.md), Desktop 2.158, `ctor_cols`), and [the page of `UNION`](https://learn.microsoft.com/dax/union-function-dax) says the type of a column of two types follows the
  conversion rules. The column's type is told so, but each value keeps its own: `MINX({CURRENCY(3), 2}, [Value]) / 7` is 0.285714… for 0.2857, and `SUMX(UNION(ROW("a", CURRENCY(3)), ROW("a", 2)), [a] / 7)` 0.714285… for 0.7143. As before [G656](#g656-a-branch-of-another-number-type-than-its-expression-keeps-its-own-2026-12-24-closed-2026-12-29), which corrected the functions that choose.
- **Found** on 2026-12-29 beside G656, asked of `bicraft-cli`; not corrected there.
- **How.** Turn the cells of a constructor, and the columns `UNION` puts one under the other, into the type of the column (`as_type`, `crates/engine/src/preview_eval_tables.rs`), in the plan by blocks (`constructed`, and where the rows of a union are joined).
- **Effort.** S (estimated). **Priority.** P3: it shows once such a value is divided, past the fourth decimal.
- **Corrected (2026-12-31, branch `claude/wrong-answers-dax`).** Each value of a list written in the question, and of a column that `UNION` makes of several tables, is of the column's one type, by the plan by blocks (`listed_rows`, `of_types`) and by the general evaluator (`constructed`, `UNION`): 0.2857 and 0.7143.
  A column of `UNION` written as `BLANK()` leaves the others their type, as in a list (`types_of_union`): DuckDB found it, both evaluators being wrong alike. One whose types are not all known keeps its values as they are.
- **Tests, seen failing**: `an-amount-over-a-whole-number-in-a-union` and `an-amount-and-a-blank-in-a-union` of `tests/documented/questions.json` (`an-amount-beside-a-whole-number-in-a-list` was right before); the family "one type for a column" of `preview_eval_batch_corrected_tests.rs`.

### G989. Rows as a filter under another relationship show a blank member in a grouping (2026-12-28, closed 2026-12-31)

- **What.** The engine users have (switch off), once it is warm, gives one row, a blank `Cat[Name]` with 1, where the general evaluator and the plan by blocks give none:
  `EVALUATE CALCULATETABLE(SUMMARIZECOLUMNS(Cat[Name], "v0", COUNTROWS(CALCULATETABLE(SUMMARIZECOLUMNS(Sales[Tag], "x", [Amt]), FILTER(FILTER(Sales, TRUE()), TRUE())))), ALL(Cal), USERELATIONSHIP(Sales[Ship], Cal[Date])) ORDER BY Cat[Name]`.
- **Which is right.** Not seen on Desktop. The two evaluations that take no shortcut agree.
- **Found** on 2026-12-28 by the random comparisons of branch `claude/desktop-values`: `BICRAFT_FUZZ_SEED=20261228 BICRAFT_FUZZ_CASES=600` of `every_fast_path_answers_as_the_general_evaluator` (model 20261237, query 4), 1 of 593. The code before that branch answers the same.
- **Left.** Which shortcut answers it, and its correction, unless the old evaluator goes first. S (estimated).
- **Priority.** P3: a query written by hand, in the evaluator that 0.16.0 leaves out.
- **Closed (2026-12-31): nobody is answered so any more.** The answer was that of the evaluator that 0.16.0 leaves out; the plan by blocks, which answers alone since ([G1010](#g1010-the-old-evaluator-leaves-the-product-2026-12-28-closed-2026-12-31)), and the general evaluator, its judge, give no row, by two ways that share no shortcut. The plan was asked again of rows as a filter under another relationship
  on 2026-12-31: the family "the rows of a variable" of `preview_eval_batch_corrected_tests.rs`.

### G942. What only Power BI Desktop can say of the answers of the engine (2026-12-28, closed 2026-12-31)

- **What.** Questions whose answer neither Microsoft's documentation nor the stored verdicts ([dax-oracle.md](dax-oracle.md)) settle, met while the plan by blocks and the evaluators were made to agree (branch `claude/engine-reunion`). All the ways of the engine now give the first answer; the second is the other reading. Each is to be asked of Desktop, then the engine corrected where it is wrong, or the verdict stored.

| | Question | Ours | The other reading |
|---|---|---|---|
| 3 | Rows of a variable of the query, filtering where another relationship is in use: on a model with an active `Sales[Date]` and an inactive `Sales[Ship]` to `Cal[Date]`, `DEFINE VAR q = FILTER(Sales, Sales[Paid] = FALSE()) EVALUATE ROW("a", CALCULATE(CALCULATE(COUNTROWS(VALUES(Cal[Month])), q), USERELATIONSHIP(Sales[Ship], Cal[Date])))` | The months of `Sales[Ship]`: rows lead by the relationships in use where they filter | Those of `Sales[Date]`, in use where the variable is defined |
| 4 | The same with a variable of a measure (`VAR q = … RETURN CALCULATE(CALCULATE(…, q), USERELATIONSHIP(…))`) | As above | As above |
| 5 | `KEEPFILTERS(ALLSELECTED(Team[Tag]))` as a filter of a measure, where facts have tags that no team has, over a many-to-many relationship: `EVALUATE ADDCOLUMNS(VALUES(Prod[Cat]), "a", CALCULATE(COUNTROWS(Sales), KEEPFILTERS(ALLSELECTED(Team[Tag]))))` | The facts without a team count: `ALLSELECTED` takes filters away, kept or not | They do not: the tags are a list |
| 6 | Rows that tie in `CONCATENATEX` because a blank is zero: `DEFINE TABLE T = DATATABLE("k", STRING, "n", INTEGER, {{"a", 0}, {"b", BLANK()}, {"c", 0}, {"d", BLANK()}, {"e", -1}}) EVALUATE ROW("c", CONCATENATEX(T, T[k], "", T[n]))` | `eabcd`: in the table's order | `ebdac`: the blanks first |
| 7 | A column of decimal numbers that holds NaN (a load of `#nan`), compared: `COUNTROWS(FILTER(T, T[x] >= 1))`, `RANKX(T, T[x])`, `MAX(T[x])` | A comparison with NaN finds the two equal | False, or an order of its own |
| 12 | A table of `ALLSELECTED` where another relationship is in use than around the iterator: on the model of 3, `EVALUATE CALCULATETABLE(ROW("a", SUMX(FILTER(VALUES(Cal[Year]), Cal[Year] = 2021), CALCULATE(COUNTROWS(ALLSELECTED(Sales)), USERELATIONSHIP(Sales[Ship], Cal[Date])))), Sales[Tag] = "1")` | The sales of 2021 by `Sales[Date]`: the filters gone back to are read by the relationships in use where they were set | Those by `Sales[Ship]`, as `ALLSELECTED()` as a filter of `CALCULATE` gives |

- **Answered by Power BI Desktop 2.161.851.0 on 2026-12-29**, BIcraft at a46560462. 5 is as ours (4 and 2). The others are to be corrected:

| | Desktop | Ours | The rule |
|---|---|---|---|
| 3 and 4 | 3 | 4 | the rows of a variable filter by the relationships in use where it is defined |
| 6 | `ebdac` | `eabcd` | a blank comes before a zero in the order of rows |
| 7 | `>= 1` finds 2 rows; `NaN >= 1` and `NaN = NaN` are FALSE; `MAX` NaN, `MIN` 0.5, `SUM` NaN; `RANKX` 1 for the NaN and for 2, then 3 and 4 | 3 rows; TRUE and TRUE; `MAX` 2, `MIN` NaN, `SUM` NaN; ranks 1, 1, 2, 3 | a comparison with NaN is false. The ranks agree with that: a row's rank is one more than the values above it, save that NaN counts among those above 0.5 and 1 |
| 12 | 2 | 3 | the rows are read by the relationship in use where `ALLSELECTED` stands |

  7 was asked of the NaN that BIcraft wrote in the file; Desktop's own load of `#nan` was not tried.
- **7 is followed since** (2026-12-29, branch `claude/the-rest-as-desktop`), by the plan and both evaluators ([the rules](../formats/dax-functions.md#not-a-number)): `compare_vals` says that there is no order, `end_table` puts NaN after the numbers for `MIN` and `MAX`, and `RANKX` counts it. The questions are `rest` in `tests/documented/desktop.json`, seen failing. Not asked, kept as they were: `<>`, a sort, `RANKX` upwards or `DENSE`.
- **Answered by Power BI Desktop 2.161.851.0 on 2026-12-28** ([the session](../dev/desktop-session.md#done-on-2026-12-28)) and followed since (branch `claude/desktop-filters`, [the rules](../formats/dax-functions.md#filters-windows-and-roles-as-desktop-answers-2026-12-28)): 1, a window without a relation goes over the iterator's rows (4);
  8, pairs across a bridge keep their own two groups; 9, `ALLSELECTED()` where nothing iterates takes nothing away; 10, `KEEP` is as `DEFAULT`; 11, `MATCHBY` that does not tell the rows apart is refused in `RANK`. Their numbers are not used again. 2 was asked with [G914](#g914-rank-over-amounts-that-a-double-does-not-tell-apart-2026-12-27-closed-2026-12-28): amounts are whole numbers of ten-thousandths, one rule for all, followed since (branch `claude/desktop-values`).
- **Also open, with an entry of its own**: [G934](#g934-under-a-role-that-hides-a-blank-member-a-list-held-in-a-variable-filters-otherwise-than-the-same-list-written-in-place-2026-12-28-closed-2026-12-31).
- **How.** A `.bim` named above becomes a file Desktop opens with `bicraft-cli convert panel.bim panel.pbix --format pbix`; the questions are pasted in its DAX query view as they are.
- **Done (2026-12-29, branch `claude/allselected-as-desktop`)**: 6, a blank comes before a zero that ties with it in `CONCATENATEX`, after it from the largest (a case of `tests/documented/desktop.json`); 12, a table of `ALLSELECTED` is read by the relationships in use where it stands. The rows that Desktop was asked 12 over are not kept: the test
  is that the ways of evaluating agree on drawn questions.
- **Left.** 3 and 4: the rows of a variable filter by the relationships in use where it is defined. A variable is to remember them, in the evaluators' variables that wait to be read and in the plan's. M (estimated).
- **Priority.** P2: 3 and 5 are measures a person may write.
- **Corrected (2026-12-31, branch `claude/wrong-answers-dax`)**: 3 and 4. The rows of a variable, of the query or of a measure, filter by the relationships in use where it is defined, whatever `USERELATIONSHIP` or `CROSSFILTER` says where they are a filter; so does a `FILTER` of them. In the plan by blocks `made_by_rels` reads them from the place the variable
  was defined at (`preview_eval_batch_run.rs`); in the general evaluator a variable remembers them (`Lazy::rels`, `rels_of_rows`). Every question of this entry is then followed.
  That a `FILTER` over the variable does as the variable follows from the rule; Desktop was asked of the variable alone.
- **Tests, seen failing**: `rows-of-a-query-variable-under-another-relationship`, `rows-of-a-measure-variable-under-another-relationship` and `rows-of-a-variable-defined-under-another-relationship` of `tests/documented/questions.json`; the family "the rows of a variable" of `preview_eval_batch_corrected_tests.rs`.

### G986. Filters, windows and roles: the next questions for Desktop (2026-12-28, closed 2026-12-31)

What Power BI Desktop 2.161.851.0 answered on 2026-12-28 is followed ([the rules](../formats/dax-functions.md#filters-windows-and-roles-as-desktop-answers-2026-12-28)). These questions tell the rules apart where one answer did not, on the models of `crates/engine/tests/documented/` (`bicraft-cli convert asked.bim asked.pbix --format pbix`).

| | Question | Ours | The other reading |
|---|---|---|---|
| 1 | `panel.bim`, pairs whose panels are not the respondents' own: `EVALUATE ROW("n", CALCULATE(COUNTROWS(Answers), TREATAS({("web", "p1"), ("phone", "p0")}, Answers[Channel], Panel[Label])))` | 4: each table is filtered by its part | 2: a row meets a pair by one of its panels |
| 2 | `panel.bim`, one of the two columns alone: `EVALUATE SUMMARIZECOLUMNS(Panel[Label], TREATAS({("web", "p0"), ("phone", "p1")}, Answers[Channel], Panel[Label]), "n", COUNTROWS(Answers))` | 3 and 3 | 2 and 2 |
| 3 | `shop.bim`, `ALLSELECTED` of the column that is filtered, where nothing iterates: `EVALUATE CALCULATETABLE(ROW("x", CALCULATE([Total], ALLSELECTED(Town[Land])), "y", CALCULATE([Total], ALLSELECTED(Town))), Town[Land] = "FR", Sales[Qty] > 1)` | 232.5 twice, every land: as `ALL` | France alone, as `ALLSELECTED()` |
| 4 | `shop.bim`, the same inside a `CALCULATE` instead of a `CALCULATETABLE`: `EVALUATE ROW("x", CALCULATE(CALCULATE([Total], ALLSELECTED()), Town[Land] = "FR", Sales[Qty] > 1))`, and in a calculated table | 136.5, and every sale in a calculated table (read in the code) | the other of the two |
| 5 | `asked.bim`, a calendar of working days (`FILTER(Cal, WEEKDAY(Cal[Day], 2) < 6)` as its table), `CALCULATE([Units], SAMEPERIODLASTYEAR(Days[Day]))` under one month | a value: no day of the column is left out | refused |
| 10 | `asked.bim`, a matrix of `Cal[Year]` in rows, `Cal[Month]` in columns and `CALCULATE([Units], SAMEPERIODLASTYEAR(Cal[Day]))`, with its totals: the total of a month is over the days of two years. **The first to ask**: such matrices are common | the whole visual is an error; without the totals of the columns, or as a table, it is not | the totals alone are blank or in error, or have a value |
| 6 | `asked.bim` under a role that filters `Years`, not `Cal`: `[Left]` | refused: the rows of `Cal` are limited | 3 |
| 7 | `asked.bim`, under `Reader`: `CROSSFILTER(Sales[Day], Cal[Day], BOTH)` | a value | refused, as `USERELATIONSHIP` |
| 8 | `asked.bim`, `RANK(SKIP, t, ORDERBY([Value]), MATCHBY([Value]))` over `VAR t = {30, 10, 20}`, and `OFFSET(1, t, ORDERBY([Value]), MATCHBY([Value]))` | the first refused, the second every row's next one | both refused, or both answered |
| 9 | A visual of columns of two tables (`Cat[Name]`, `Prod[Name]`) under `[Units] <= 4`, and one of columns alone whose conditional formatting reads a measure that is blank for some rows | every pair of rows that exists, where the condition holds for it; in the second, the rows where the measure is blank are left out by one of our two evaluators | the pairs that have a value; every row |

- **Answered by Power BI Desktop 2.161.851.0 on 2026-12-29**, on the same models, BIcraft at a46560462. 5, 6 and 7 are as ours; the others are to be corrected:

| | Desktop | Ours | The rule that explains it |
|---|---|---|---|
| **10** | **Values, on an ordinary calendar**: 2025 is 1, 2, 3 for February, May and September, total 6; the totals of the months, over two years, 1, 2, 3 and 6 | the whole visual is an error | Dates that leave some out are refused **only when the calendar is on the one side of a both-directions relationship** |
| 1 | 2 | 4 | a row meets a pair by one of its panels |
| 2 | 2 and 2 | 3 and 3 | the same |
| 3 | 136.5 twice | 232.5 twice | `ALLSELECTED` keeps the filters of the `CALCULATE` around: [the rule](../gaps-open.md#g1062-what-allselected-goes-back-to-when-it-is-another-calculation-item-2026-12-29) |
| 4 | 136.5; in a calculated table 136.5 too | 136.5; 419.5 in a calculated table | the same |
| 8 | both refused; the second: `MATCHBY` cannot be used with the columns that table functions add | the first refused; the second 2030 in every row | `MATCHBY` over a column that is not of the model is refused in every window function |
| **9** | under `[Units] <= 4`: every pair that exists where the condition holds, a blank passing, no other pair. **With a formatting measure on the product's name**: the 4 pairs that exist (blank and Loose, Bikes and Road, Hats and blank, Hats and Cap), Cap without colour | the first as Desktop. **The second draws 12 pairs, every category with every product**; and `Prod[Name]` alone, formatted, has a blank row more than Desktop's Cap, Loose, Road | a formatting measure neither takes a row out nor adds one: the rows are those of the columns alone |

- **10, how it was told apart.** `asked.bim` itself relates its calendar both ways, to `DayNote`: there Desktop refuses, as we do ("SAMEPERIODLASTYEAR … attend une sélection contiguë quand la colonne de date provient d'une table du côté 1 d'une relation bidirectionnelle"), the matrix with its totals and the months alone; the table of years and months and the years alone have values.
  With that relationship taken out of the model, and nothing else changed, everything has a value; put back between `Sales` and `Cal`, it is refused again. `CALCULATE([LY], Cal[Month] IN {2, 9}, Cal[Year] = 2025)` is then 4.
  Without the relationship, on dates with holes, `SAMEPERIODLASTYEAR` and `DATEADD` by a year, a month and a day all answer (3, 3, 6 and 3 sales; 30, 30, 62 and 60 dates), where ours are four errors. `PARALLELPERIOD`, `PREVIOUSYEAR`, `PREVIOUSMONTH`, `NEXTMONTH` and `DATESYTD` answer in both programs, with one value, with or without the relationship.
  So the refusal of `breaks_off` needs one more condition. The usual report, one direction, must not be refused.
  **Corrected the same day** (`takes_no_hole` in `preview_eval.rs`, by both ways of the engine; test `days_with_holes_are_moved_but_under_a_filter_both_ways`).
- **Done (2026-12-29, branch `claude/allselected-as-desktop`)**: 3 and 4 by [the rule of `ALLSELECTED`](../formats/dax-functions.md#what-allselected-goes-back-to-2026-12-29); 8, refused in every window function; 9, a measure that formats a visual of columns alone adds no row and takes none out (`grid` in `preview.rs`). 3, 4 and 8 are cases of `tests/documented/desktop.json`,
  9 is `a_measure_that_formats_a_list_changes_none_of_its_rows`.
- **Left.** 1 and 2: pairs across a bridge. A row is to meet a pair by one of its panels, which no mask of the rows made beforehand says once a cell keeps one panel (2 is then 2 and 2): the pairs are to be read where the filters of the cell meet, by both ways of evaluating. M (estimated). 9 over DirectQuery (`preview_dq_agg.rs`) was not looked at.
- **Where.** `preview_eval_together.rs` (1, 2).
- **Priority.** P2: 1 and 2 are figures, wrong without a word.
- **Corrected (2026-12-31, branch `claude/wrong-answers-dax`)**: 1 and 2, now 2, and 2 and 2, as Desktop. A filter of pairs on tables that a bridge relates shows a row where one of its pairs does, with the other filters there: `Engine::across_mask` (`preview_eval_together.rs`) reads the filters once for each value of the side that has the fewest, up to 4,096 of them; past that the question is
  refused in words, where it had a wrong figure. The cells of a visual that are the pairs of the filter are read together (`Run::met_by_cells`), as those filtered by a column that no bridge leads to; where a cell has a filter that comes through the bridge itself, each is asked alone (`Run::not_across`), a scan for each: 67 sellers over a million rows
  took 0.23 s. The values that a table gives a grouping are narrowed by the filters on its own columns, the part of the pairs on it included, not by which rows another table shows (`Engine::on_its_own`). 9 was still wrong over imported rows where a list has columns of several tables: a product's name and a tag of its sales, coloured by a measure, listed every product with every tag (nine rows for three) when its rows were kept as columns; `listed_with_values` (`preview.rs`) lists the pairs that exist, as over a source read live (`a_measure_that_formats_a_list_changes_none_of_its_rows_over_a_source`, seen failing).
- **Tests, seen failing**: `pairs-met-by-one-of-its-panels` and `pairs-in-a-visual-of-one-of-their-columns` of `tests/documented/desktop.json`; the family "pairs across a bridge" of `preview_eval_batch_corrected_tests.rs`.

### G934. Under a role that hides a blank member, a list held in a variable filters otherwise than the same list written in place (2026-12-28, closed 2026-12-31)

- **What.** In the engine users have and in the general evaluator, under a role that hides rows of a dimension while facts of theirs stay visible, `VAR t = VALUES(Prod[Cat]) RETURN SUMX(SUMMARIZECOLUMNS(Prod[Cat], t, "@x", COUNTROWS(Sales)), [@x])` is 45, and with `VALUES(Prod[Cat])` in the place of `t` it is 69: the variable leaves out
  the sales without a product, the list written in place does not. The plan by blocks answers 69 to both.
- **Which is right.** Not known: it was not asked of Power BI Desktop. The two should be one answer.
- **Found** by the random comparisons of [G868](../gaps-open.md#g868-a-general-way-of-evaluating-by-blocks-2026-12-26): `what_was_refused_held_to_roles_answers_as_the_general_evaluator` with `BICRAFT_FUZZ_SEED=68833487` and 2,400 cases, model 68833487032, queries 15 and 19. Older than the branch that found it. Near [G872](#g872-the-blank-member-of-a-category-under-a-role-in-an-iterator-two-answers-2026-12-26-closed-2026-12-28) and [G901](#g901-a-sum-over-the-values-of-a-column-whose-rows-a-role-hides-all-counts-one-that-is-not-listed-2026-12-26-closed-2026-12-28).
- **On the joined tree** (2026-12-28, branch `claude/engine-reunion`): the plan by blocks answers as the two others, 45 and 69. One more question for Desktop, beside those of [G942](#g942-what-only-power-bi-desktop-can-say-of-the-answers-of-the-engine-2026-12-28-closed-2026-12-31).
- **One answer since 2026-12-28** (branch `claude/two-answers`), 69, in every evaluator: a table given as a filter takes the facts under the hidden blank member in, held in a variable or written there. Desktop settles the written one: under the roles `SalesBig` and `CatX` of `tests/dax_rls/rls_sr.bim`,
  `CALCULATE([Total], VALUES(Region[Region]))` is 57 and `CALCULATE([Total], FILTER(ALL(Region[Region]), ISBLANK(Region[Region])))` 7, though `VALUES` lists no blank (2.160, `rls_several_roles_keep_a_blank_row_only_for_a_blank_key`). A variable is the value of its expression
  ([Microsoft Learn](https://learn.microsoft.com/dax/best-practices/dax-variables)), so it filters as that expression does; read elsewhere it lists what `VALUES` lists. No row that a role hides is told: the facts counted are those the reader sees.
  `Engine::listed_in_a_filter` in `crates/engine/src/preview_eval.rs`, and its like in `preview_eval_batch_run.rs`. Test: `a_table_filters_alike_in_a_variable_and_written_there`, seen failing.
- **Left, for Desktop.** The variable itself, under the same roles: `EVALUATE ROW("held", VAR t = VALUES(Region[Region]) RETURN CALCULATE([Total], t))`. Ours: 57, as written there. The other reading: 50, the variable having lost the blank member where it was made.
- **Answered by Power BI Desktop 2.161.851.0 on 2026-12-29**, under both roles: 57 for the variable, 57 written in place, and `VALUES(Region[Region])` lists East and West. As ours: nothing to correct, this entry can be closed.
- **Effort.** S. **Priority.** P3: a check on Desktop.
- **Closed (2026-12-31)**: Desktop answered as BIcraft does, for the variable and for the table written in place.

### G611. A measure of dates mixes dates and numbers (2026-12-24, closed 2026-12-31)

Found by comparing visual calculations of dates with the same measures (G544).

- **Done (2026-12-26, branch `claude/wrong-answers-measures`).** A blank date plus or minus a number is a date, 1899-12-30 and those days, as a visual calculation gives, by every evaluator but the
  row-by-row one, which only answers past the others' limits (it was that number). Test: `a_blank_date_plus_a_number_is_a_date`.
- **What.** The data's column says `double` for every measure, so readers of the data tell a measure
  of dates by its texts, and take for a date a text that writes one (an exported `[Name]` of `2024-02-29` is
  `2024-02-29 00:00:00`). A visual calculation of the same text gives dates on every row (1899-12-31) and a `dateTime` column.
- **To do.** Type a measure's column in the data by the measure (`Engine::measure_type`) and store its numbers as dates
  when it is one, as `typed` does for a query's calculations (`crates/engine/src/dax_query.rs`); see how Desktop draws the
  day of a blank date plus one.
- **Asked of Power BI Desktop 2.161.851.0 (2026-12-28, [the session](../dev/desktop-session.md#done-on-2026-12-28)).** A blank date plus one is 1899-12-31, as BIcraft. The type of the column was not looked at.
- **Effort.** S. **Priority.** P3.
- **Corrected (2026-12-31, branch `claude/wrong-answers-dax`).** The data of a visual names the texts of a measure that write a date, where the measure gives dates or numbers in other rows (`texts_like_dates`, `dated_texts` in `crates/engine/src/preview.rs`): the CSV and the workbook write them as they are, and the dates beside them as dates.
  A measure that gives texts alone was a column of texts already. One that gives dates alone keeps the type `double` in the data and is read as dates by its values, which nothing tells wrongly. Left as it is: a text that writes the same day as a date in another row of the same measure is written as that date's text.
- **Test, seen failing**: `a_text_that_writes_a_date_beside_dates_is_exported_as_a_text` (`export_data_tests.rs`).

### G1150. The documents of 0.16.0 tried on the program: what is left (2026-12-29, closed 2026-12-31)

- **Done** (branch `claude/notes-true-016`). The notes of 0.16.0, the comparison with 0.15.2 and the changelog of the version were tried sentence by sentence on this version and on 0.15.2 (`af10cd9cb`), both built with the development profile: some 100 questions of DAX and M, reports, roles, projects and exports made for it, the window on Linux.
  - **Said and not so, corrected**: `MATCHBY` that does not tell the rows apart was already refused by 0.15.2 but in `RANK`; a share of the total chosen in a slicer showed the plain amounts under "filters ignored", not an error; a refusal says why, not what to change (the notes do); the changelog still spoke of four slower gestures; a saved `.pbix` is up to 8 % larger, 0 to 1 % on small files.
  - **Eight entries taken out of the changelog**, of faults that no published version had: `(a, b) IN` with large whole numbers, NaN in a list held by a variable, a calculated column that counts its own table, `ALLSELECTED` of a column in nested iterators, a time limit over rows a question made, the facts of columns read from an open folder,
    the folder of sums that would no longer have been used, a question refused for a column while others give memory back. So was the order of `CONCATENATEX` by values of several types: in one text it is an error, as in 0.15.2.
  - The help of `file.save`, `report.render`, `report.export_pdf`, `dax.evaluate` and `visual.rows` says the new fields of their answers; [mcp.md](mcp.md) no longer tells how the former engine read an export.
- **Left.**
  - **An average of amounts and whole numbers over a table written in the query keeps more than four decimals**: `AVERAGEX({1, 2, 3}, IF([Value] > 1, CURRENCY([Value] / 3), 2))` is 1.2222333333333333, where the same over a table of the model is rounded to four, and `AVERAGEX({1, 2, 3}, CURRENCY([Value] / 3))` too.
    The answer names the column `double` in both cases, where that of `COALESCE` or `MAX` is `decimal`. 0.15.2 rounds none of them. Not looked for in the code. S (estimated).
  - **One conditional format with more than 50 conditions colours nothing**, without a word, in 0.15.2 as here (40, 49 and 50 conditions drawn, 51 and 100 not): `decode_conditional` in `crates/engine/src/visual_conditional.rs` takes no more than the dialog writes, where `preview_format.rs` allows 500.
    BIcraft writes none; a file made elsewhere can hold one. S.
  - The refusals of `SAMEPERIODLASTYEAR`, `DATEADD`, `MINX`, `MAXX` and `RANK` give the cause in the words of the function, not what to do about it (add the year, take the totals away). S.
  - The total that became that of 30 December 1899 ([G1032](../gaps-open.md#g1032-a-second-reading-of-what-0160-changes-2026-12-28)) was not seen here in 0.15.2 in three tries: the sentence rests on its test and on the measure written there.
  - **Not tried**: Windows, macOS, a database, Power BI Desktop, a workbook damaged by chance ([the changelog](../../CHANGELOG.md), G1080), the times and the memory, taken as measured on 2026-12-29.
- **Priority.** P3.
- **Corrected (2026-12-31, branch `claude/wrong-answers-dax`).**
  - The average over a table written in the query is rounded to four decimals, 1.2222, since an `IF` has one type (G656) and a column of such a table too (G1057): asked again.
  - A rule of more than 50 cases is read, drawn and shown in the dialog, up to 5,000, by one limit in the command, the drawing and the window (`a_rule_of_many_cases_is_read_whole`, seen failing).
  - The refusals of `SAMEPERIODLASTYEAR` and `DATEADD`, of an iterator over true and false, and of `MATCHBY` say what to do: filter one run of days or take the totals away, count with `IF(<condition>, 1, 0)`, add the columns that tell the rows apart.
  - The rest was told, not left: what was not tried then belongs to the checks of each release.

### G1130. The totals of a visual filtered by a measure: what is left (2026-12-29, closed 2026-12-31)

- **What.** A table, a matrix or a Gantt filtered by a measure had no total evaluated: the renderer and the page added its rows up, averages and distinct counts too, and nothing said so. Found while G1102 was corrected.
- **Done (2026-12-29).** Its totals and subtotals, "Show value as" and the levels its visual calculations read are evaluated under the groups that the filter keeps (`kept` and `filtered` in `crates/engine/src/preview_untotalled.rs`), compared with `CALCULATE` over the filtered groups.
- **Answered by Power BI Desktop 2.161.851.0 on 2026-12-29**, on eight products of three kinds under `Average > 4`. **The totals and subtotals are those of the groups kept, as corrected**: table 7.00 (average), 11.11, 5 (distinct), 700, share 1.00, where all the groups give 4.59, 10.56, 6 and 824; matrix 6.40 and 459 for Bikes, 7.00 and 90 for Hats, 8.50 and 151 for Parts. BIcraft gives them at a46560462. A card is 824 in both. Two differences:
  - **The rows of a share by `ALLSELECTED()`**: Desktop 0.31 City, 0.22 Lamp, 0.34 Road, 0.13 Straw, over the 700 kept; ours 0.27, 0.18, 0.29, 0.11, over 824, beside a total of 1. The filter of the visual is part of what `ALLSELECTED()` goes back to, in the rows as in the total.
  - **A matrix with columns** (names in rows, years in columns, average and amount). Desktop holds the filter to the groups of the **rows**: a name that passes keeps all its cells. Ours holds it to each cell, so it takes out Road 2024 (average 2, amount 40) and Straw 2025 (4 and 20), and the totals follow:

    | | Desktop | Ours |
    |---|---|---|
    | 2024 | 6.60, 318 | 7.75, 278 |
    | 2025 | 7.50, 382 | 8.67, 362 |
    | Total | 7.00, 700 | 8.14, 640 |

  - **Not so of a chart with a legend**, as ours: names on the axis and years in the legend, the filter is on each pair (Road has no column in 2024, Straw none in 2025). A chart by kind (539 and 172) and a matrix closed at its first level (459, 90, 151, total 700: the filter is on the names under it) are as ours too.

- **Done (2026-12-29, branch `claude/allselected-as-desktop`)**: the two differences above (`by_groups` in `preview_untotalled.rs`). Where the visual is a matrix with columns, or a measure of it reads `ALLSELECTED`, the groups that the condition keeps are found first and then filter the question of the visual.
  Tests: `the_shares_of_a_visual_filtered_by_a_measure_are_of_what_it_shows`, `a_measure_filter_of_a_matrix_is_on_its_rows`.
- **Left.**
  - Past 100,000 groups kept, and where the filter cannot be applied to a source (DirectQuery, not tried), the totals say "Not computed"; a visual whose measure reads `ALLSELECTED` says why it shows nothing, as its rows would have other figures. M.
- **Priority.** P3.
- **Done (2026-12-31, branch `claude/wrong-answers-dax`).** Asked over a source read live: totals, averages, and shares by `ALLSELECTED()` of a table filtered by a measure are those of the same rows imported, and of the groups kept (`the_totals_of_a_table_filtered_by_a_measure_are_of_what_it_shows_over_a_source`). They are evaluated up to 1,000,000 groups kept, as many as the
  cells of a matrix filtered by a measure it does not show; past that the totals say "Not computed", and a visual whose measure reads `ALLSELECTED` says why it shows nothing: no figure is wrong there.

### G1063. Two faults the rewritten calculation groups found (2026-12-29, closed 2026-12-31)

- **What.** `calc_groups_same_tests.rs`, now with `ALLSELECTED()`, drawn 3,000 times and more on seeds not used before. Neither comes from calculation items chosen in a slicer ([G1062](../gaps-open.md#g1062-what-allselected-goes-back-to-when-it-is-another-calculation-item-2026-12-29)); whether 0.15 has them was not tried.
  - **`ALLSELECTED()` in an iterator of a row that is of no table of the model, without any calculation group.** `EVALUATE SELECTCOLUMNS({1}, "a", CALCULATE(SUMX(VALUES(Town[Land]), DIVIDE(CALCULATE(SUM(Sales[Amount])), CALCULATE(SUM(Sales[Amount]), ALLSELECTED()))), Town[Shop] = "Paris"))` on
    `crates/engine/tests/documented/share.bim` gives 0.2 by the plan by blocks and by the engine as it is, 1 by the general evaluator. The rows of `SUMX` are the innermost, and Paris is filtered around them: 1 is expected. `ROW`, `SUMMARIZECOLUMNS` and `ADDCOLUMNS(VALUES(…))` in place of `SELECTCOLUMNS({1}, …)` give 1.
  - **The type of a measure under an item that another item selects**, amounts being fixed decimal numbers: "less", `SELECTEDMEASURE() - CALCULATE(SELECTEDMEASURE(), G[Item] = "part")`, "part" being a share. The measure is told to be an amount where it is a decimal number, or the other way round, so a
    division or a running sum has four decimals in one place and all of them in another: 8.0564 for 8.056383. By both ways of evaluating. Seen with `BICRAFT_FUZZ_CASES=5` and `BICRAFT_FUZZ_SEED=1510670385` (a visual), 1510670485 and 1510670545 (queries).
- **Where.** `opened` and `shown_by` (`preview_eval_batch_run.rs`, `_single.rs`) for the first; `type_items_of` and `shown_type` (`preview_eval_calc.rs`), which do not see an item chosen inside an expression, for the second.
- **Priority.** P3: a query nobody writes, and the fifth digit of an amount. S and M (estimated).
- **Closed (2026-12-31, branch `claude/wrong-answers-dax`).**
  - The first is right since the rule of `ALLSELECTED` of 2026-12-29: 1, asked again, and kept as `allselected-in-a-row-of-no-table` of `tests/documented/questions.json`.
  - The second is corrected: the type of a `CALCULATE` is told under the item that its filters choose (`G[Item] = "part"`, `IN {"part"}`, `TREATAS({"part"}, G[Item])`), or without the group's where `ALL` or `REMOVEFILTERS` takes the item away; under a filter that may choose several items the type is told where each of them gives the same, else each value keeps its own (`type_calculated` in `preview_eval_calc.rs`).
    The visual calculations that read such a measure have its type too (G716, G620).

### G882. The queries of a model's documentation are searched for secrets, not left out (2026-12-26, closed 2026-12-31)

- **What.** `model.document {m_source: "redact"}` writes the text of the queries with the values it recognises replaced, as `file.redact` did before 2026-12-26
  ([G876](../gaps-open.md#g876-a-redacted-copy-what-is-told-and-not-settled-2026-12-26)): what it does not recognise stays, and nothing lists it.
- **Left.** Say so where the choice is made in the app, or write the queries by the shape alone (G876's looser option), or list what was kept. `omit` leaves them out today.
- **Where.** `redact_model` in `crates/engine/src/redact.rs`, `crates/engine/src/model_doc.rs`, `crates/ui/src/backstage.rs` (`document`).
- **Effort.** S (estimated). **Priority.** P2.
- **Done (2026-12-31, branch `claude/nothing-private-shown`).** `m_source: "redact"` writes the shape of each query alone (`crates/data/src/m/shape.rs`): the functions, the keywords, the usual names of options and the names of the model's own objects.
  Every other name, text and number is replaced, the comments are left out, native SQL with its literals too: nothing is searched for there, so nothing is missed. A query in the source's own language is left out, by `omit` as well, which showed it.
  The document says what is as its author wrote it (formulas, descriptions, but for the connection values recognised), and the app where the choice is made. Tests, seen failing without it: `a_models_documentation_keeps_the_shape_of_its_queries_alone`, `nothing_of_the_authors_stays`.

### G1153. A memory limit is reached sooner by the rows a role hides (2026-12-29, closed 2026-12-31)

- **What.** Seen by the twin of [G1080](../gaps-open.md#g1080-every-way-a-reader-is-told-something-judged-with-a-twin-2026-12-29) over imported tables (`ways.py --ways view`, seed 111601, model 0), on a machine of 16 GB with other work on it: the export of the underlying data of a line by day (a step over 2,040,952 rows) is given in one file and refused in the other,
  "the query needs more memory than its cap: … with 1152.4 MB already held by its other tables". The twin has more hidden rows, which the columns it reads hold in memory.
- **What a reader is told by it.** That the tables hold more than they see, and roughly how much where the words say what is held. No value, no name.
- **To do.** For a server's readers, leave the sizes out of the words, as the refusal to read the rows of the roles does (`UNREAD`, `crates/engine/src/preview_rls.rs`). That the limit itself comes sooner is so wherever hidden rows are held. S.
- **Priority.** P3.
- **Done (2026-12-31, branch `claude/nothing-private-shown`).** Under a server's model roles a refusal of memory says that there is not enough of it, now or for one question, without a size, a number of rows, a table or a column, in every way an answer leaves: page, actions, exports, records, queries, tools (`crates/engine/src/untold_sizes.rs`).
  The author, View as and whoever is held to no role read the sizes as before. Judged on 200 random models with a role, each with a twin that hides more rows, by 15 questions under five limits: the same words (`a_reader_is_told_the_same_whatever_their_roles_hide`, seen failing without it). That the limit is reached sooner by hidden rows is as it was: they are in memory ([auth.md](auth.md)).

### G1071. A question stopped while it readies a refreshed column loses the column's rows for everybody (2026-12-29, closed 2026-12-29)

- **What.** In a project whose rows are those of its last refresh, a column is made ready by the first question that reads it, and what the file gave goes then ([G916](#g916-the-rows-of-a-projects-last-refresh-are-held-twice-once-value-by-value-2026-12-27-closed-2026-12-28)). A loop of the plan by blocks
  ends when its reader leaves or its time is over (G960). Where it ended there, the rows had been taken out and nothing was made of them: every question on that column then said "its rows are not there", until the project was opened again.
- **Where it is.** In the lead of 0.16.0 since the two were joined. In no version published. Found by the test of many readers once it was joined with them (seed 2; seed 1 in one run of two).
- **Corrected (branch `claude/reunion-017`).** The column is made whole, whoever leaves (`pool::unstopped`, `crates/engine/src/preview_own_rows.rs`). Test, seen failing without it: `a_question_that_leaves_loses_no_rows`. The test of many readers passed on nine seeds since.
- **Not searched.** Other places that take the only copy of something out before a loop that may stop: the derived values of a column (`preview_store.rs`, `replace`) and the stores of `crates/vertipaq` were looked at, not the whole crate.

### G1031. Four tests of the engine that fail since three lots were joined (2026-12-28, closed 2026-12-29)

- **What.** `cargo test -p bicraft-engine --lib` on `lead-merge-1225c` at 91d547847 (with `claude/ready-to-tell-016`, which changes four descriptions there and no code): 2,146 passed, 4 failed. Before `claude/desktop-values`, `claude/last-before-switch` and `claude/judge-outside` were merged, all 2,134 passed. By every evaluator, not only the plan by blocks:
  - `amounts_are_told_apart_by_their_ten_thousandths`: `RANKX` over a table of a variable gives one rank to 90,000,000,000,000.0002 and .0001, where `RANK` tells them apart.
  - `questions_of_moments_amounts_and_averages_have_one_answer`: `RANKX(ALL(Sales[Qty]), CALCULATE(AVERAGEX(Sales, IF(Sales[Qty] > 3, Sales[Qty], Sales[Amount])) / 7))` ranks five values first together, or one first and four second, as it is asked.
  - `questions_of_reports_are_answered_as_other_engines_do`: two questions by month without the year under `DATEADD` and `PARALLELPERIOD` expect figures; they are refused since `DATEADD` refuses days that do not follow each other ([G571](../gaps-open.md#g571-time-functions-what-only-desktop-can-settle-2026-12-24)). The stored answers are to follow the rule.
  - `every_question_of_place_is_answered_as_the_general_evaluator_does`: 1 wrong, of 80 places, 80 pages and 80 ranks drawn. It may be the second one again: not looked into.
- **Corrected (2026-12-29, on `lead-merge-1225c`).** The keys that `RANKX` sorts by in the plan by blocks were the doubles of large amounts (`ranked_keys`, `preview_eval_batch_run.rs`): they are the amounts themselves. That is the first, the second and the fourth. The two questions of the third are asked to be refused (`refused` in `crates/engine/tests/judged/questions.json`).
- **Seen passing (2026-12-29, Linux, branch `claude/faults-left-016`)**: the four.
- **Seen passing on Windows and macOS (2026-12-29)**: the four, in the full runs of the joined tree on GitHub's machines.

### G1093. A test of the questions refused among others fails on the joined tree (2026-12-29, closed 2026-12-29)

- **What.** `a_question_refused_among_others_is_answered_in_its_turn` said "no question was refused among others": the answers were right, and what it guards was not tried.
- **Why.** The facts of columns are kept since the lots were joined, and a question that has them lets go of its own and has room enough. **Corrected** by lot `review-joins-016`, joined here on 2026-12-29: each question is asked of a file whose columns are not read yet, and each must have been refused once.
- **Again on macOS (2026-12-29).** The question served first was refused 16 bytes: it looked whether others ran after it was refused, and the last of them had ended in between. It looks before it asks now (`charge_bytes`, `column_read`, `tick`). Seen once in a full run on GitHub's machine; no test makes the moment happen each time.

### G1065. Five of BIcraft's visuals are empty, without a word, under their smallest size (2026-12-29, closed 2026-12-29)

- **What.** A Marimekko, a calendar, a Scatter+, a Line / Area+ and a Waterfall+ of 120 x 80 pixels with their margins, or of 160 x 120 with a title, show an empty box and say nothing. The twelve others draw something. From 170 x 160 with a title all seventeen draw. Seen by `bicraft-cli render` on the pages of `examples/visuals-gallery.json` made small.
- **Why.** [G1016](../gaps-open.md#g1016-bicrafts-own-visuals-in-small-places-2026-12-28) made and tests them from 120 x 80 pixels of drawing; the title and the margins leave less, about 87 x 48 and 115 x 47 here.
- **To do.** Under their smallest size, a mark that the visual is too small (the "+250" of the others), in the renderer and in the TypeScript alike; and those sizes in `own_sizes_tests.rs`. S to M (estimated).
- **Priority.** P3.
- **Closed 2026-12-29** (branch `claude/no-empty-box`). A visual under 120 x 80 px that draws none of its data says "Not enough room to draw.", whole, on several lines or a point smaller, and else how many rows it does not draw ("+250"), in the renderer, the page and the TypeScript of Power BI alike. The Venn diagram, the matrix and the organization chart were silent too in some cases. The sizes are in both `own_sizes_tests.rs`. Not seen in Power BI Desktop ([G1086](../gaps-open.md#g1086-no-visual-is-an-empty-box-without-a-word-what-is-left-2026-12-29)).

### G1011. A time limit is looked at between two operators (2026-12-28, closed 2026-12-28)

- **What.** The plan by blocks looks at the clock, and at a cancellation, before each operator. One that goes over tens of millions of values made by the query ends first: `EVALUATE ROW("x", SUMX(CROSSJOIN(SELECTCOLUMNS(GENERATESERIES(1, 5000), "a", [Value]), GENERATESERIES(1, 5000)), SIN([a] * [Value])))` with a limit of 1 s stops after 8
  (`dev` build, 4 cores; without a limit it takes 10 to 12 s). The time goes where 25 million products are numbered, each different one once (`numbers` and `grouped` in `preview_eval_batch_cols.rs`), for a function asked once for each different argument (`Run::asked`). The evaluator refused such a table past 2 million rows.
- **Why it matters.** A server's limit (`--max-dax-timeout`) and *Cancel* wait for the operator. Questions over the rows of a model stop within half a second in those tried.
- **To do.** Give the loops of `grouped` a flag that the tasks of the pool read, raised by the clock or a cancellation, as the expressions of texts look between waves of 64 tasks (`WAVE`); or not number the arguments of a function when a sample says that they are nearly all different. S to M (estimated).
- **Priority.** P2: rows made by the query, by the tens of millions.
- **Closed (2026-12-28), by the stop flag of the pool** (`claude/askers-new-engine`, [storage-engine.md](storage-engine.md#worker-pool), "Told to stop"), which was not joined when this was written; `claude/switched-on-checked` measured it. The question above, asked with 1 s, ends 0.06 s after it, the start of the process included.
  Eleven questions over 9 to 25 million rows that the query makes (products, texts, sets, medians, ranks, joins, groups, a long text put together), each with limits of 0.15 to 2.5 s: 0.64 s late at the most (`FORMAT` of each row, then the first five), a third of a second for the others but one (0.42), on 4 cores that ran a test suite beside.
  `values_made_by_the_query_are_numbered_with_looks_between` counts the looks, not the seconds: it fails when the loops that number values no longer look.

### G998. A short list of a file read cold reads a column whole with the plan by blocks (2026-12-28, closed 2026-12-28)

- **What.** With `BICRAFT_BATCH=1`, off by default (no user sees it), the first `TOPN(20, SELECTCOLUMNS(Scenes, "id", Scenes[Id], …), [bytes], DESC)` of a `.pbix` just opened reads the column `Id` whole, where the engine as it is reads its twenty rows alone ([G852](../gaps-open.md#g852-a-file-opened-cold-what-is-left-2026-12-26)). The answer is right; the first list of a large file may wait longer (not measured).
- **Found** on 2026-12-28 by `a_list_reads_what_it_shows_in_its_rows_alone` (`crates/engine/src/open_cold_tests.rs`), which fails with the switch on. It fails the same way on `lead-merge-1225c` at dfd7f353, without the branch that found it (`claude/functions-by-blocks`).
- **Where to look.** Not traced. `Run::dict` (`crates/engine/src/preview_eval_batch_run.rs`) asks for every value of a column (`col_values`) whatever rows are shown.
- **Left.** The cause, then the values of the rows shown alone. S to M (estimated).
- **Priority.** P2: before the plan is switched on.
- **Closed (2026-12-28, branch `claude/switch-on`).** The plan reads what a short list shows in its rows alone, and tells the values of the column that orders it by its ids: `a_list_reads_what_it_shows_in_its_rows_alone` passes with the plan on.

### G809. A list of the largest rows holds every row in memory (2026-12-25, closed 2026-12-25)

- **What.** `TOPN(100, SELECTCOLUMNS('Captures', …three texts with a value for each row…, "a0", 'Captures'[Cloud]), [a0], DESC, …)` over 10 M rows took 10.8 GB
  and over 30 s, alone on a machine of 16 GB (model `captures` of `engine-bench unseen`, seed 452980, question 22, build 35f58e75c, 4 threads).
- **Closed by** the lists of rows found by the column store ([G800](../gaps-open.md#g800-the-rows-of-a-table-are-computed-one-by-one-when-a-list-of-rows-is-filtered-or-sorted-2026-12-25)). Measured again on the
  joined tree (ef93709f, the same model, question and machine size): 19 ms, 1.2 GB at most; 4.3 s and 1.5 GB for the first question, which reads the texts from the file.
- **Over the other models.** Three seeds drawn after that build (129246, 466936, 841542), all sixteen models at 10 M rows, 4 threads, 1,440 questions: none over 4.2 s or 2.2 GB.

### G745. Two iterators whose last digits depend on the way they are computed (2026-12-24, closed 2026-12-25)

- **What.** Two cases of the random comparison of [G686](../gaps-open.md#g686-the-slowest-questions-of-unseen-data-what-costs-them-2026-12-24)'s row expressions, wrong
  before that work too (the build before it fails on both).
  - `AVERAGEX(T, VAR a = T[Amount] RETURN MIN(BLANK(), RELATED(D[Price])) + a)`, of Currency columns: 87.4498 from the general evaluator, a
    Currency's four decimals, and 87.44984631217838 by blocks, which lose the type of a `MIN` beside a blank.
  - `SUMX(FILTER(T, …), 0.17)` in the cells of a visual: 14.110000000000001 or 14.109999999999996, as the rows are counted first or
    added one by one: the last digits of a double, not another value.
  - `SUMX(F, 0.37 * F[G])` in a cell whose whole numbers add up to 0 (2026-12-25): the products added one by one leave some
    10^-16, the combinations weighed by their rows give 0. The comparison of the products then sees two answers
    (`products_of_columns_have_the_digits_of_the_evaluation_row_by_row`, `BICRAFT_FUZZ_CASES=25`, `BICRAFT_FUZZ_SEED=9300097`), before the
    two lots were joined too. Exact sums of doubles (branch `claude/cards-and-doubles`) would settle it.
- **Seen with** `row_expressions_by_blocks_give_the_bits_of_the_evaluation_row_by_row`, `BICRAFT_FUZZ_CASES=1` and
  `BICRAFT_FUZZ_SEED` 4300092 and 4500051 (among 2,400 cases on each of six seeds).
- **Closed (2026-12-25, branch `claude/expressions-with-exact-sums`).** Sums of doubles are exact and rounded once on every way
  ([G772](../gaps-open.md#g772-sums-of-doubles-what-is-left-2026-12-24)), vectors included, and amounts beside whole numbers are added in units on
  every way: the three cases have the evaluator's bits with vectors, with arrays and combination by combination, and the seeds
  4300092, 4500051 and 9300097 pass. Test: `the_last_digits_do_not_depend_on_the_way`.

### G786. An iterator over a `FILTER` may read an aggregation under the filter's condition (2026-12-25, closed 2026-12-25)

- **Gap.** `SUMMARIZECOLUMNS(Magasin[Region], "v", SUMX(FILTER(Ventes, Ventes[Quantite] < 2), MAX(Ventes[Quantite])))` gives 293, the rows kept
  times 1, where the general evaluator gives 2,637, the same rows times 9: `FILTER` is no filter of the context, so `MAX` reads
  every row of the region. The value is wrong, not its last digits. `AVERAGEX` too, and `ADDCOLUMNS(VALUES(…), …, CALCULATE(…))`.
- **Seen with** `row_expressions_by_blocks_give_the_bits_of_the_evaluation_row_by_row`, `BICRAFT_FUZZ_CASES=25`, `BICRAFT_FUZZ_SEED=9200061`,
  one of 14,400 cases on six seeds: 793 rows, relationships filtered both ways, keys without a match, and a grouping column with one value.
- **What is known.** It is on `lead-merge-1224b` before the row expressions on vectors were joined to it, with the blocks on or off, so the fault is
  in neither. On the same model it does not show by `Produit[Categorie]` or by month, nor with `ROW` and the region as a filter; nor on
  a model of 1 M rows with a column of one value.
- **Where.** Not found. `iterator_cells` (`crates/engine/src/preview_eval_iterx.rs`) turns the condition into filters of the context
  (`kept_in_each_cell`) for a body that must then read the row alone.
- **Effort.** S (estimated). **Priority.** P1: a wrong number, in a rare shape.
- **Closed (2026-12-25, branch `claude/expressions-with-exact-sums`).** The fault of
  [G773](#g773-a-measure-read-in-the-body-of-an-iterator-over-a-filtered-table-can-be-another-2026-12-25-closed-2026-12-25), found on another
  branch and corrected while this entry was written: `iterator_cells` asks whether the body reads the row alone. Seed 9200061 passes
  on the tree that has both, on vectors and without. Test: `an_aggregation_in_the_body_reads_the_rows_of_the_cell`.

### G794. A measure read for rows that CALCULATETABLE chooses is under the filters that chose them (2026-12-25, closed 2026-12-25)

- **Gap.** `SUMX(VALUES(Cal[Month]), SUMX(CALCULATETABLE(Prod, ALL(Cal)), [Units]))` counted the sales of every month once for each month: seven times the
  right number on the data it was found on. `CALCULATETABLE` chooses the products under filters of its own; `[Units]` is evaluated in the context around
  them, that of the month, and in the row. Found by reading the rewritings beside those of G773, before the random questions had it.
- **Cause.** An iterator in the rows of another table, over `CALCULATETABLE(T, …)`, a `FILTER` or a `TOPN` of one, is rewritten as a `CALCULATE` with the
  same filters (`Engine::of_related`), its body inside. A measure, a `CALCULATE` or a `RELATEDTABLE` of the body then has these filters too. It is
  the same where the row filters their columns itself (a sale fixes its product and its day), and wrong elsewhere: `ALL(Cal)`, `Cal[Year] = 2021` or
  `Sales[Qty] > 1` over the rows of a dimension, or `USERELATIONSHIP`.
- **Correction.** Such a body is rewritten only when each filter is on columns of the expanded table iterated (`Engine::replaced_by_rows`); else the
  evaluator computes it.
- **0.14.0 does not have it**: the same questions give the evaluator's answers there. It came with the measures computed for all rows at once.
- **Which reports.** An iterator over the members of a table, and in it another over `CALCULATETABLE` of a dimension, with a measure: products bought in any month, their
  sales of this one.
- **The other places read** (`preview_eval_cells.rs`, `over`, `rowaxes`, `cellrows`, `within`, `topn*`, `leading`, `factrows`, `iterx`): no other body or condition is evaluated
  under filters that should only choose its rows. Random questions of their own ask it from now on: `a_body_over_chosen_rows_reads_the_context_of_the_cell`
  (`preview_eval_same_bodies_tests.rs`).
- Test: `a_measure_of_rows_chosen_under_other_filters_is_not_under_them`.

### G795. A Currency column of blanks alone added to a number makes a decimal number (2026-12-25, closed 2026-12-25)

- **Gap.** `AVERAGEX(Sales, (RELATED(Prod[Price]) + Sales[Qty]) * MAX(Sales[Qty]))`, `Price` a Currency column without one value: -2.0948275862068964 by blocks,
  -2.0948 by the evaluator. Found by the random questions of G794 (seed 20031, query 3).
- **Which answer.** That of four decimals: Currency and a whole number make Currency, whatever the row holds, Currency times a number is
  Currency, and so is its average ([Currency arithmetic](../formats/dax-functions.md#currency-arithmetic), a table read from Microsoft's engine).
- **Cause.** The values of a column of blanks are held as numbers by the blocks of machine values (`preview_eval_blocks_typed.rs`); a sum of two such sides was a
  number without asking the types of the expressions. They are asked now, and the block is computed by the values that say their type.
- **0.14.0 has it**, and by every way: its evaluator does not give the type of a blank to a sum either (corrected there on 2026-12-24).
- **Which reports.** A price or a discount column still empty, in a measure that averages it with a number times an aggregation: digits past the fourth, no other difference.
- Test: `a_currency_column_of_blanks_makes_amounts`.
- **A second fault of the same arrays**, found by the same questions (seed 8000187, query 7): the rows of an iterator over whole numbers that read a sum
  of the cell of exactly 2^63, or just past it, a decimal number since no whole number of 64 bits holds it, added the greatest whole number instead, 2^63 - 1. A value
  that a whole number does not hold is now left to the values that say their type, as elsewhere (`Way::each`). 0.14.0 does not have these arrays, nor
  this fault. Which reports: none likely, sums near 9.2 × 10^18. Test: `a_whole_sum_of_two_to_the_63_stays_a_decimal_number_in_a_body`.

### G785. A table of two columns filtered by a measure shows a row the reference does not (2026-12-25, closed 2026-12-25)

- **What.** A table visual of two columns and no value, `Info[Grade]` and a column of `Sales`, filtered by values of a
  third table's column and by a measure (`[Units] = 6`; `[Units] > 8`), has no row by the evaluator with the storage engine off. The
  way that makes the visual's rows one by one (`set_row_by_row_first`, the last one compared) gives one row, blank in
  `Info[Grade]`. The other ways give none. Which is right was not looked into: the reference is taken as right by the test.
- **Older than the work that found it**: the tree it started from (9722ab87) gives the same row for both seeds.
- **To see it.** `BICRAFT_FUZZ_CASES=1` with `BICRAFT_FUZZ_SEED=710125`, then `720181`, and the test
  `every_way_to_a_visuals_rows_gives_the_same_windows` of `bicraft-engine`.
- **Beside it**, the same day: `every_fast_path_answers_as_the_general_evaluator` with `BICRAFT_FUZZ_SEED=740132` does not end in four minutes, on
  the older tree either, and holds several GB: a question the general evaluator takes too long over, not looked into.
- **Left.** The cause, then the query as a test of its own. It may be the one of the window under roles that
  [G720](../gaps-open.md#g720-a-filter-and-a-sum-what-is-left-2026-12-24) names (seed 1600233): not compared.
- **Where.** `crates/engine/src/preview.rs` (`ROW_BY_ROW_FIRST` says where the rows are made one by one).
- **Effort.** S to M (estimated). **Priority.** P2.
- **Closed (2026-12-25, branch `claude/rare-wrong-answers-left`).** The row made one by one was right, and the reference wrong. The fault is that of
  [G778](#g778-what-desktop-shows-of-a-partners-blank-member-under-a-measure-filter-2026-12-24-closed-2026-12-28), corrected on
  `claude/wrong-answers-of-the-fuzz` before the two branches met: the two questions, taken from the tree of `claude/the-cost-around-the-scan`
  (d066d8809, where both seeds still fail) and asked of the same data here, give one row on each of the five ways.
  - **Which answer.** The row. The product sold (`Prod`) has no row in `Info`, joined one-to-one, so its sales are under the blank row of `Info`, as the same
    visual shows with `[Units]` beside the columns: 6 in the first question, more than 8 in the second. A filter on the measure keeps that row. What
    Desktop's visual shows was not seen (G778 keeps that).
  - **0.14.0 has it** (both questions run on `f5a4a28dc`: no row but when made one by one). Met by a table or a slicer of columns alone, one of them of a table joined
    one-to-one that lacks some rows, filtered by a measure and by a column of the other table.
  - Test: `a_filtered_list_of_two_columns_keeps_the_blank_row_of_a_partner`.

### G735. Three answers of the fast paths that are not the evaluator's (2026-12-24, closed 2026-12-25)

- **What.** Random comparisons of the fast paths with the general evaluator found three answers that differ. They
  are older than the branch that found them: its starting point (64327136) gives them too.
  - **A wrong sum.** Two iterators of a visual grouped by a column of the fact, one reading a second table and one a
    third: `EVALUATE SUMMARIZECOLUMNS(F[Qty], "v0", MINX(F, F[Qty] * RELATED(G[Taux])), "v1", SUMX(F, F[Qty] * 1.5 +
    RELATED(D[Poids]))) ORDER BY F[Qty]`. The general evaluator, and the storage engine cell by cell, give 543, -192, 143, 422 for
    the first groups of `v1`; the iterators computed for all the groups at once give 647, 646, 1251, 1676. `v0` is right.
  - **A row of blanks more.** `EVALUATE SUMMARIZECOLUMNS(Cat[Rank], Prod[Name], "v1",
    COUNTROWS(VALUES(Prod[Name]))) ORDER BY Cat[Rank], Prod[Name]`, seven rows by the evaluator, eight by the storage engine
    with its caches as they are (the first way the test tries): the eighth is two blanks and 1. Which of the two is right, and
    whether cleared caches change it, was not looked into.
  - **A last digit.** `EVALUATE ADDCOLUMNS(VALUES(Magasin[Region]), "v", CALCULATE(VAR q = 1 RETURN
    SUMX(Ventes, (MIN(RELATED(Produit[Prix]), BLANK()) + -(Ventes[Montant]))) + 0 * q))`: -20293.8402 row by row,
    -20293.84020000001 by blocks.
- **To see them.** `BICRAFT_FUZZ_CASES=2400 BICRAFT_FUZZ_SEED=93377`, tests
  `grouped_iterators_match_the_reference_evaluator` and `row_expressions_by_blocks_give_the_bits_of_the_evaluation_row_by_row`
  of `bicraft-engine`; for the row more, `BICRAFT_FUZZ_CASES=1 BICRAFT_FUZZ_SEED=93423` and
  `every_fast_path_answers_as_the_general_evaluator`.
- **Seen again (2026-12-25), on the tree that joins the speed lots.** The first query, on sixty random models, and the last one, on
  ninety-six, the seed's own among them, give the evaluator's answers. Which correction did it was not looked for. The row of blanks was not
  asked again: the test draws other questions from its seed now.
- **Left.** The row of blanks: which answer is right, and its cause; then each query as a test. S to M.
- **Where.** `crates/engine/src/preview_eval_iterx.rs`, `preview_eval_blocks.rs`.
- **Closed (2026-12-25, branch `claude/rare-wrong-answers-left`).** The row of blanks is right; every way gives it here, eight rows on the data of seed 93423.
  - **Which answer.** Some products have no row in `Info`, joined one-to-one: `Info` has a blank row, `Prod` has one with it, and the
    next table of the snowflake, `Cat`, has one as soon as `Prod` does ([dax-functions.md](../formats/dax-functions.md); both rules were checked against Microsoft's
    engine, their combination was not). `VALUES(Prod[Name])` counts that row, so the group of the two blanks has a value, 1, and stays.
  - **Cause.** The blank row given by a one-to-one partner was not passed on to the next table, unless the partner had been asked first: the evaluator, which asked `Cat` first,
    left the row out; caches filled in another order had it. The correction came with the blank rows of inactive relationships
    (6b3cd1fd, `Engine::has_blank_row`), which `claude/threads-well-used` did not hold. Read in the code of both, not run on that branch.
  - **0.14.0 has it**: seven rows on every way. Met by a visual with a column of a table that a dimension leads to, the dimension joined one-to-one to a table without all its
    rows, and a value that counts members (`VALUES`, `DISTINCTCOUNT` of the dimension); a sum of facts is blank there, and hides the row.
  - Test: `a_grouping_by_two_dimensions_lists_the_blank_row_values_counts`.

### G773. A measure read in the body of an iterator over a filtered table can be another (2026-12-25, closed 2026-12-25)

- **Gap.** In a visual, `SUMX(FILTER(T, condition), … MAX(T[c]))` can give a wrong number without a word. The rows a condition on the
  row keeps are made filters of the context for all the cells at once (`Engine::kept_in_each_cell`, `preview_eval_factrows.rs`), and the body is then evaluated in that
  context: `MAX(T[c])` reads the filtered rows, where DAX reads those of the cell, since `FILTER` does not change the context.
  Found by the random row expressions (`row_expressions_by_blocks…`, seed 9960193), and again on a model of 1 M rows:

      SUMMARIZECOLUMNS(T[c], "v", CALCULATE(SUMX(FILTER(T, 1.56 = BLANK() || T[c] <= 1),
        VAR a = T[c] * 0 + 1 RETURN a * MAX(T[c])), T[c] > 0))

  gives 4,163 in each cell; the same `CALCULATE` in a `ROW`, and the general evaluator, 33,304 (4,163 rows, the greatest value 8).
- **Why it matters.** A wrong number, silently, in a form that is rare (an aggregation read in the body, beside a condition on its column) and legal.
- **What is known.** There before `claude/cards-and-doubles`: the tree it starts from (`fcb3a8b6`) gives the same number, with or without the blocks. Not
  corrected there, which was to write down what it met. The path has to be left when the body holds a value read in the filter context, as `grouped_blocks`
  leaves it (`Program::contextual`), and the seed kept as a test. Whether the shared iterators and `kept_context` ask it was not looked at.
- **Depends on.** Nothing.
- **Closed (2026-12-25).** The rows a condition keeps are made filters for a body that reads the row alone (`Engine::cond_deps`, in
  `iterator_cells`); any other is evaluated cell by cell. `iterate_kept` asked it already, and a count of rows has no body.
  The same fault was in two rewritings of an iterator as a `CALCULATE`: over `FILTER(T, condition on one column)`
  (`kept_by_a_column`) and over `RELATEDTABLE` or `CALCULATETABLE` (`of_related`); a body that reads the filter context
  (`reads_context`) is no longer rewritten. 0.14.0 has none of the three. Test: `an_aggregation_in_the_body_reads_the_rows_of_the_cell`;
  the seeds 9200061, 93377 (2,400 cases) and 9960193 differed before the last correction and no longer do.

### G671. A visual of measures that each read two others does not end (2026-12-24)

- **Gap.** `measures_in_one_context_nest_a_thousand_deep` (`crates/engine/tests/model/deep_tests.rs`) does not end: stopped after
  ten minutes on one core, in `Engine::empty` (`crates/engine/src/preview_eval_held.rs`), which called itself at every level.
- **Cause (read, not corrected).** `empty` tells what a measure is worth where no row shows. It follows each measure named, and
  forgets what it found: a chain where each measure reads the two before it is walked once per path, so the work doubles or nearly at each
  level. Neither the evaluation's work nor its time limit is counted there, so nothing stops it.
- **Evidence.** Linux, on `lead-merge-1224b` with the lot of G628 (which does not touch that file) and without it, where the
  test alone was stopped after 90 seconds.
- **Want.** Each measure's answer kept for the evaluation (its tables with it), and the work counted.
- **Effort.** S (estimated). **Priority.** P2: a report whose measures are built on one another may never show.
- **Done (2026-12-24).** The merge review ([G672](../gaps-open.md#g672-the-merges-of-24-december-after-eight-read-again-what-is-left-2026-12-24)) keeps what each measure is for the grouping, with its
  tables; the same fault as in G666.

### G628. A top N filter over an aggregation table loses a row of columns alone (2026-12-24)

- **Gap.** A table visual of `Cat[Key]` and `Cal[Month]`, no value, with the filter "top 1 `Cat[Key]` by
  `[Lines]`" (a count of rows), shows months blank, 11 and 12 when a user-defined aggregation table answers it, and
  months blank, 1, 11 and 12 from the detail table. `total_rows` and exports follow.
- **Evidence.** `BICRAFT_FUZZ_SEED=1514057816 BICRAFT_FUZZ_CASES=1`, test
  `user_defined_aggregations_answer_as_the_detail_table` (`crates/engine/src/preview_eval_same_tests.rs`), found by its
  2,400 cases; the gate's cases do not meet it. The same on the merged tree of 2026-12-24 without branch
  `claude/merge-speed-again`.
- **Want.** The rows of the detail table: which combinations of columns exist is asked of the facts, or of an
  aggregation that keeps them all.
- **Where.** Not looked for: `crates/engine/src/preview_user_aggs.rs` and the combinations listed for a visual
  without a value (`Engine::combos`, `preview_eval.rs`).
- **Effort.** S (estimated). **Priority.** P2: a wrong answer, in a rare shape.
- **Done (2026-12-24, branch `claude/aggregation-tables-agree`).** The lost row was the third list of
  [G593](#g593-three-lists-that-differ-from-the-same-rows-imported-2026-12-24), found again on a tree without that
  correction: the recorded seed, asked by the questions of that tree, fails with the correction undone and passes with it. The
  comparison was then widened (`summarized` in `preview_eval_same_tests.rs`: four aggregation tables, some of them in half
  of the models; matrices with subtotals, charts, slicers, blank keys, filters on values, a top N of any column, items with
  no data, distinct counts, first and last dates, roles, conditional formats, error bars and shares of a total), for the
  aggregations BIcraft makes itself too. Five faults, corrected:
  - a conditional format or an error bar that reads an aggregation the visual does not show read the detail table without
    its relationships: every row had the colour of the grand total. Such an aggregation is now matched like a value;
  - what formats, sorts or divides a value by its field still named the detail column once the value was read from an
    aggregation table; every field the visual names is now replaced together;
  - "Show value as" lost the `%GT` of the column's name;
  - an aggregation table that maps the order date answered by month when the detail table is related to the calendar by its
    ship date. It hands over now.
  - a collapsed matrix answered so said it had colours, an empty list of them, for rows it does not show.
- **Measured.** Eight seeds of 2,400 cases of the model's aggregation tables, eight of 1,200 of BIcraft's own: no
  difference. Seven visuals of three models (150,000, 300,000 and 600,000 sales, other aggregation tables in each) take 0.84
  to 1.06 of the time before, median 0.97, the same tables answering (development build, 4 cores).
- **Left.** [G670](../gaps-open.md#g670-aggregation-tables-what-they-cannot-be-told-to-promise-2026-12-24).

### G593. Three lists that differ from the same rows imported (2026-12-24)

- **What.** Found while G592 was compared; no calculation group is needed for the first two, and all three were the same
  before that lot. Not corrected there.
  - `a_filter_a_blank_passes_keeps_what_the_source_groups_nothing_of` (`preview_eval_dq_same_tests.rs`) fails on Linux: over
    DirectQuery, a list of products under `[Units] <= 4` leaves out the product never sold.
  - A slicer over an empty DirectQuery table lists nothing, while over the same rows imported it lists the blank item (seeds
    42299399, 42299400 and 42299406 of `visuals_of_a_source_answer_as_over_its_rows_imported`, `BICRAFT_FUZZ_CASES=300`, a real
    PostgreSQL). See also G572, slicers over DirectQuery.
  - A table of two columns without a value, under a top 1 of the blank key by a measure, has a row less with user-defined
    aggregations (seed 1514057816 of `user_defined_aggregations_answer_as_the_detail_table`, `BICRAFT_FUZZ_CASES=6000`).
- **Done (2026-12-24, branch `claude/lists-that-differ`).** Three causes, each corrected for every shape that shares it:
  - The products under `[Units] <= 4` were those of the groups alone. It was corrected by the lot of G285 that landed on the
    same day (`parts.strict` in `preview_dq_agg.rs`), before this one: the test passes on the tree this lot starts from.
  - A slicer never added its blank item where the related rows stay at a source. It now asks the source for the distinct keys of each
    relationship, kept for the session, and compares them as the model does
    ([model-objects.md](../formats/model-objects.md#lists-of-columns-alone-g593-2026-12-24)); the empty table was only what the test had been shrunk to.
    Slicers of several columns of one table, one-to-one relationships, snowflakes and Dual or imported
    tables beside DirectQuery ones are the same path. Two whole keys past 2^53 that share their double were one key in this comparison.
  - A list of columns of several tables is that of the rows of one table that reaches them all, the first of the model. Where aggregation
    tables answered its top N, the detail table was unrelated in the copy and the next table (`Stock`) gave the list. The
    same happened over DirectQuery under a top N of another fact than that table. Both now keep to one rule (`listed_table` in
    `preview.rs`).
  - Found by the longer comparison: a condition on a value the evaluator refuses over the aggregation tables (more
    combinations than it asks one by one) was left out, and said so, where the detail table could apply it. The detail table answers.
- **Comparison.** `list` in `preview_eval_same_tests.rs`: lists of one to three columns of one table or several, tables and slicers, sorted
  or not, under conditions on columns and on measures (blank or never blank), a top N, roles and items with no data. Asked over the fake
  server on every run, over a real PostgreSQL when there is one, over aggregation tables, and every way a visual's rows are made.
- **Left.** What only Desktop can settle and the slicers over several tables are in [G572](../gaps-open.md#g572-a-page-against-sql-what-is-not-settled-or-compared-2026-12-24).
- **Effort.** S.

### G237. Distinct counts over periods (2026-12-22)

- **Gap.** Distinct counts over sliding or cumulative periods sort every id again (6.5–8.5 s, 0.9–1.4 s in a prototype).
- **Evidence.** Finding 5 of the [engine review of December 2026](design-engine-review-2026-12.md): its workload, load, places in the code and risks. BIcraft's own numbers.
- **Want.** The change that finding describes, with results identical to today's (last digits of doubles only where the review says so), checked against the general path.
- **Done (2026-12-22).** `count_union` counts with a bitmap from one id per 128 codes, within the query's memory, and sorts otherwise; counts identical (rolling 28 days by day: 0.81–0.88 s, 5.59–6.28 s before). Reusing the bitmap between periods was measured and not kept.
- **Effort.** S.

### G1. Structural PBIX edits are not reachable from the CLI or MCP — fixed

- **Status.** Fixed on 2026-10-13. `file.save` / `file.save_as` on a PBIX write structural
  edits with their VertiPaq data (`pbix-package.md` §8, "Structural saves"):
  - tables, columns and relationships added or removed, tables and columns renamed (same
    lineage tag, new name: object rows renamed, storage untouched), tables given new data
    (replaced in two stages, relationships rebuilt);
  - new commands `table.import` (CSV file or text with culture-aware type inference, an M
    `#table` literal, or a DAX `DATATABLE`/`{…}`/`ROW`/`CALENDAR` literal; CSV is stored as an M
    `#table` literal partition, so the table stays refreshable) and `table.set_data`;
  - calculated tables (DAX literals, else the viewer's DAX evaluator; columns inferred from
    the result) and calculated columns (evaluated row by row, in dependency passes);
  - `bicraft_pbix::structural::DataModelEditor` (encoder → `H$`/`R$` → storage rows → ABF →
    XPress9), `bicraft_metadata::write_structural_sqlitedb_renamed_at`;
  - metadata-only saves keep the fast path; report-only saves keep `DataModel` untouched.
  Desktop 2.158 opened every case tried and returned the expected values through DAX queries:
  an imported CSV table with a relationship to an existing table, a measure and a card; a
  removed calculated column and a removed import column; a calculated table (`FILTER` over a
  table, including a calculated column added in the same save), a `DATATABLE` table and two
  calculated columns (values identical to Desktop's own computation); a renamed table and a
  renamed relationship column; replaced data; a 200 000-row import. A full refresh of the
  imported table in Desktop succeeded with unchanged values. Timings (release, local sample):
  metadata-only or calculated-column save 0.2 s; 200 000-row CSV import with a relationship
  3.8 s.
- **Leftovers done (2026-10-14).** Engine-checked with the structural check of the development oracles (the
  engine `ImageLoad`s each save and answers like its own deployment; `metadata-sqlitedb.md`,
  "Engine check of the structural writer"):
  - a data column added to an existing import table: its `m` partitions run again and the
    values are matched to the stored rows through the stored columns (any stored row order);
    refused, with `table.set_data` as the way out, when the query no longer returns the stored
    rows;
  - many-to-many (no stored index, blanks and duplicates on both sides), one-to-one (two
    indexes) and both-direction relationships;
  - user hierarchies: `hierarchy.add` / `hierarchy.remove`, written with their `U$` node table
    (identical to the engine's), on new, replaced and stored tables;
  - tables of several `m` partitions written and replaced per partition (one dictionary per
    column, row numbers continuing, `PartitionStorage.DataObjectId` = position);
  - `column.remove` on a calculated table rewrites its expression with `SELECTCOLUMNS` (the
    engine would bring the column back otherwise);
  - a replaced table keeps its perspective memberships (new measures are now written before
    perspectives and translations, so they can name them).
  Desktop 2.158 opened two saves of the local sample made through the commands (new tables with
  many-to-many, one-to-one and both-direction relationships, a hierarchy, a table of two `m`
  partitions, a calculated table; then a data column added from the query, one partition given
  new data, a calculated-table column removed, a hierarchy on the two-partition table) and
  answered every DAX and MDX query as the engine oracle did.
- **PBIX from scratch (2026-10-14, M5).** A new model, a `model.bim`, a PBIT or a PBIP without
  `.pbi/cache.abf` saved as `.pbix` gets an empty database image (fresh `metadata.sqlitedb`,
  engine backup layout, database key file) and every table through this structural writer
  (`docs/formats/datamodel-fresh.md`); a table whose source cannot run is refused by name or,
  with `empty_tables`, written without rows (tables without rows now take the engine's form: no
  dictionary file, no `H$` table). Engine oracle: expected values everywhere; Desktop 2.158
  opens the files, draws visuals with the data, refreshes a CSV table with identical values and
  keeps roles and hierarchies.
- **Left.**
  - `m` partitions run in BIcraft's M evaluator (G21: literals, Enter data, transforms, local
    files under `data_root`; no connector is run); other sources are refused with the reason.
  - Calculated tables are evaluated by the engine's DAX evaluator, including `ADDCOLUMNS`,
    `SUMMARIZE(COLUMNS)`, `SELECTCOLUMNS`, `GENERATESERIES`, `CALENDARAUTO`, set functions and
    text/`FORMAT` functions (66 probes match the engine, 2026-10-14, G21); anything else is
    refused with the reason.
  - A relationship whose "one" end (or a one-to-one end) is a stored value-encoded column is
    refused (the column would have to be re-encoded as hash; the engine does that on
    refresh). Incremental-refresh policy-range partitions are not re-evaluated (a table with
    them cannot be given new data per partition); `table.set_data` gives any table one
    partition. Renaming inferred columns is supported since 2026-10-14 (G15).
- **Where.** `crates/engine/src/pbix_struct.rs`, `crates/engine/src/pbix_new.rs`, `crates/engine/src/preview_eval_struct.rs`,
  `crates/engine/src/hierarchy.rs`, `crates/pbix/src/structural.rs`,
  `crates/metadata/src/structural/` (`add.rs`, `hierarchy.rs`, `rename.rs`),
  the structural check; from scratch: `crates/{abf,metadata,pbix}/src/fresh.rs`, the fresh-model check.

### G2. Report edits are not saved into a PBIX or PBIT — fixed

- **Status.** Fixed on 2026-10-13. `file.save` / `file.save_as` on a PBIX or PBIT write the
  edited report back in the form the package holds (`bicraft_pbix::write_report`):
  - PBIR parts: changed documents rewritten (compact JSON, as Desktop writes them in a PBIX),
    new pages and visuals added, removed ones deleted, untouched documents byte-identical;
  - legacy `Report/Layout`: patched in place by the new `bicraft_layout::write_layout`
    (untouched sections and visuals keep their text; edits the layout cannot carry are refused);
  - `SecurityBindings` is dropped when report parts change: Desktop rejects a package whose
    report parts no longer match it (checked, `pbix-package.md` §9);
  - an unedited model keeps its compressed `DataModel` (no XPress9 round trip on a report-only
    save).
  Desktop 2.158 opened every case tried (identity, moved visual, added visual with fields and
  title, page added and removed, `report.apply`, active page, report + measure, legacy layout
  edits, PBIT).
- **Left.** Converting a legacy report to PBIR inside a package is not offered (never done
  silently); legacy edits with no mapping yet (theme, bookmarks, page bindings, report settings)
  fail the save with the list.

## P1

### G643. A measure for each row of a large table (2026-12-24, closed 2026-12-31)

- **What.** At 1,000,000 rows, of the 180 measures of [G642](../gaps-open.md#g642-twelve-businesses-against-another-engine-2026-12-24),
  135 show on a page within a second, 16 take 1 to 6 s and 29 are refused ("the measures need more work than the preview allows",
  or "take longer"); 23 of those pass 30 s as a query too. Measured on a cloud machine (Linux, 4 cores, 15 GB), an optimized
  build without link-time optimization, one visual at a time, results cleared before each, one run.
- **Done (2026-12-24).** A context transition on a row of a table of more than 8,192 rows read the facts once a row; it shares
  one grouped scan now, as for smaller tables (`row_codes`). At 100,000 movements and 12,600 lots, lots below zero:
  14.7 → 4.5 s, 498 → 1.7 million rows read.
- **Done (2026-12-24, second step, branch `claude/measure-for-each-row`).** The rows of a table are computed at once. At 1,000,000
  rows one of the 180 measures is refused on the page and 13 take 1 to 7 s, 27 and 2 before on the same machine and day; at 10,000 and
  100,000 none is refused and all show within a second ([times](benchmarks-log.md#a-measure-for-each-row-of-a-large-table-2026-12-24)).
  - **A row is a filter by its number**, not a flag for each row of its table and of those it leads to, and the rows of a table that
    leads to others are cells of a finer grouping, read from scans they all share: the value of each lot, claims without a payment
    ([storage-engine.md](storage-engine.md#the-rows-of-a-table-as-cells-preview_eval_rowaxesrs-preview_eval_onerowrs-2026-12-24-g643)).
  - **A condition that compares a column with a value of the row**, and the last value of each, are read from groups in the order of
    that column: the next call of the same caller, the last report of each task
    ([storage-engine.md](storage-engine.md#the-rows-of-a-cell-in-order-preview_eval_withinrs-2026-12-24-g643)).
  - **Averages of averages**: a table held by a variable, with columns added and a condition on them, is computed over the cells.
  - **Calculated columns** take the same way: "the previous end of the same customer" over 100,000 rows, refused after
    120 s before, adds under 0.1 s.
  - **The page's cap** counts a row read by a pass over columns for an eighth of one the evaluator visits.
- **Done (2026-12-24, third step, branch `claude/iterations-shared`).** On the tree of `lead-merge-1224b`, where other lots had already
  brought most of the times above under a second, 26 of the 180 were refused on the page at 1,000,000 rows and 18 are now, none that was
  answered before; every answer is DuckDB's ([benchmarks-log.md](benchmarks-log.md#a-row-at-a-time-2026-12-24)).
  - **An average of averages for each pupil** reads the facts once for all of them: an iterator evaluated in many contexts that differ by a few codes
    is computed for every one ([storage-engine.md](storage-engine.md#iterators-shared-between-contexts-preview_eval_itersharedrs-2026-12-24-g643)).
  - **A function of one column in a condition** (`VALUE(LEFT(…))`) is evaluated once for each value, not in each cell, whatever the number of values up to
    4,194,304; a list (`IN D`) and conditions that hold only together no longer list the rows.
  - **The page's cap** counts a row of a pass over the columns for an eighth of one the evaluator visits.
- **Done (2026-12-28, branch `claude/table-measures`), by the plan by blocks, on by default since.** The 180 visuals are all answered on the page at 1,000,000 and at 10,000,000 rows (8 were refused at the larger size), every
  answer the reference's; at 1,000,000 rows two take over half a second, none a second, where 15 and 5 did ([times](benchmarks-log.md#the-visuals-of-twelve-businesses-by-the-plan-2026-12-28)).
  - **A matrix is one question**: its first query makes its levels too; what a level adds up is made of a finer level's exact sums, and what depends on nothing rolled up is copied
    ([rules](batch-evaluation.md#subtotals)). A level that does not add up (a distinct count, a last day) is read for itself, once for its kind.
  - **The rows of a place in order** (the next stay of a patient, a caller's calls within a day, a lot's stock at each quarter) and **the last value of each cell** (`MAXX(TOPN(1, …), …)`)
    are read by halving, on every thread ([rules](batch-evaluation.md#the-rows-of-a-cell-in-order)).
  - **Between two limits** each row is added once, to the stretch it is in. What an iterator computes from its row alone is computed once a row of the table. Filters that do not reach a table no longer part what is asked of it.
  - **Conditions on two columns** (begun by a day, and not ended or without an end) are a scan for each day where the days are 64 at most, instead of a join of the rows with the days: Churn 4.6 → 0.25 s at 10,000,000 rows.
  - A table of a variable made of what is rolled up (`VAR l = VALUES(Prod[Id])` read in a condition) gave a wrong total while this was written; drawn questions found it and it was corrected before the branch was given.
  - The old evaluator is as it was: it refuses 1 of the 180 on the page at 1,000,000 rows, 20 at 10,000,000.
- **Left.**
  - **The former evaluator** (`BICRAFT_BATCH=0`), which leaves ([G1010](#g1010-the-old-evaluator-leaves-the-product-2026-12-28-closed-2026-12-31)): a matrix reads the rows again for each total; the value of each row on one thread; not taken by its shared pass: a table without a column of different values,
    a `USERELATIONSHIP` in the rows of a table with several relationships to another, `TOPN` of more than one row, by two keys or for a text, a comparison with two columns, a condition with `||`, iterators that restore `ALLSELECTED` or
    take a bare aggregation of the rows around. Nothing more is planned there.
  - **By the plan**, over half a second at 1,000,000 rows: Visit Length (0.59 s: the first and the last moment of each visit, by device and day, then their average) and Revenue Earned (0.68 s: an expression of each subscription and each year it
    runs in, computed for each such pair). At 10,000,000 rows these take 5.6 and 5.7 s, and 13 of the others 2 to 5 s. What each pair costs is not measured apart, so no floor is given.
  - **A running balance by account** (`CALCULATE([Balance], FILTER(ALL('Date'), 'Date'[Date] <= Last))`, each entry at the rate of its month) at 10,000,000 rows: 3.8 s, 0.8 by the former evaluator, which adds up each day once and then the days. The plan computes each entry once,
    then adds each to every quarter that follows. S (estimated): days added up first, as the stretches between two limits are.
  - **Decimal numbers between two limits** where the cells are as many as the rows: their exact sums are no difference of two others, so each row is given to each cell that sees it. M (estimated).
  - **The first rows of a list from a file just opened** read whole columns by the plan: corrected since ([G1008](#g1008-a-short-list-from-a-file-just-opened-by-the-plan-by-blocks-2026-12-28-closed-2026-12-29)).
- **Where.** `crates/engine/src/preview_eval_batch_finer.rs`, `preview_eval_batch_ordered.rs`, `preview_eval_level_values.rs`; the old evaluator: `preview_eval_over.rs`, `preview_eval_rowaxes.rs`, `preview_eval_within.rs`, `preview_eval_onerow.rs`.
- **Effort.** M for the decimal numbers.
- **Done (2026-12-31, branch `claude/cells-asked-together`).** Decimal numbers between two limits are the difference of two exact sums, in whole multiples of their last bit: 1,000,000 cells over as many rows in 0.6 s, stopped before (`decimal_numbers_between_limits_are_added_once`). A running balance, asked again, needed nothing: over 10,000,000 rows, 4 threads,
  0.06 s for 700 cities by month and 0.15 s for 100,000 members by year, on a model drawn for it and not the one of the entry. What is said of the former evaluator goes with it ([G1010](#g1010-the-old-evaluator-leaves-the-product-2026-12-28-closed-2026-12-31)).

### G1204. Over DirectQuery, the total of a table filtered by a measure counts a group that the filter leaves out (2026-12-30)

Closed on 2026-12-30, for 0.16.1. What is left beside it: [G1210](../gaps-open.md#g1210-texts-equal-in-dax-and-stored-apart-over-a-database-read-live-what-is-left-2026-12-30).

- **What.** Two texts that the rows of a visual keep apart, such as `É` and `é`, or `straße` and `strasse`: where a filter on a measure keeps one of the two groups, the total over a DirectQuery table is that of both. The same tables imported give the total of the one kept. The rows are the same, and nothing says it.
  Two sales, `[Lines]` by `Sales[Tag]` under `[Amt] <= 100`: one row of 1, a total of 1 imported and of 2 over the source.
- **Cause.** The groups kept, as every list of members, become a list on their columns (`Cond::In`). A constant is compared with a DirectQuery column by DAX's `=`, on purpose ([model-objects.md](../formats/model-objects.md)); the list went the same way, `É` for `é`, and
  one DirectQuery column among several made the imported ones beside it go so too.
- **Done.** The list of a filter is matched as the model stores texts, whichever way its table is read (`Matched`, `crates/engine/src/preview_eval.rs`), in the condition evaluated and in the texts sent to the source (`text_condition`, `preview_dq.rs`). A comparison (`=`) and DAX's own `IN` are as before.
  The first N that a source tells are its texts as the column holds them (`preview_dq_having.rs`), and it is asked for them where two texts are equal by `=` too, which had to be refused.
- **The places**, each asked of the tables imported, live, and live with one of them imported, by four ways of reading the source (`crates/engine/src/preview_eval_dq_apart_tests.rs`, no server needed):

| Place | Before, live |
|---|---|
| Total of a table filtered by a measure, one column or two | wrong: 1,346 for 44 |
| "Show value as" of it | wrong: 0.8 % for 25 % |
| A measure that goes back by `ALLSELECTED`; a matrix with columns, its rows, subtotals and total | wrong: the matrix showed the lines left out |
| The first N of a column | right; asked of the source now where two texts are equal by `=` too |
| What a click lights up in a chart filtered by the first N of a column it does not show | wrong: 1,317 lit in a column of 17 |
| A member followed in a decomposition tree | wrong: the children of both |
| A slicer's items, picked or all but them; a click in another visual | wrong: filtered by both |
| See records of a mark, or under such a filter | wrong: the rows of both |
| Exports, collapsed levels, a drillthrough page | the same lists, by reading the code; no test of their own |

- **Checked.** Seeds 1651028 and 1651045 against PostgreSQL 16 fail on the code before (questions 8 and 5) and pass. 1,416 new random questions on PostgreSQL 16 and 312 on MariaDB 10.11 (its collations without case or accents among them), live beside imported, none different; the lists of filters now keep such texts in that comparison.
  Each of the six tests fails on the code before.
- **A source that cannot tell two texts apart** in its own SQL gives no wrong figure here: its texts are read under an exact collation or the rows are read, and the list is applied to what comes back. Nothing had to be refused.

### G1224. The first click on a report's button was lost on a slow page (2026-12-30, closed 2026-12-30)

- **What.** In 0.16.0, an embedded report in Chromium: the pointer comes onto a navigation button, presses 60 ms later and lets go after 60 ms.
  The page did not change, most of the time on some machines; a second click always worked, and so did the first when the pointer had rested.
- **Why.** Two mechanisms, both between the press and the release:
  - **The press was timed by the frames.** egui gives a press and its release the time of the frames that take them in, and sees no click past
    0.8 s. The browser draws the page on its one thread: the frame that took the press first drew the button's look under the pointer. Seen with
    the page's thread six times slower: press at 5,826 ms and release at 5,886 by the browser's clock, 1,008 ms of drawing in the frame of the
    press, the release taken in at 6,873. That look is kept once drawn, so the next click was on time. A finger has no hover before it, and is
    lost the same way. The window had the same fault where its own frames are late.
  - **The click was read on the page as drawn at the release.** An answer of the server come meanwhile sent it to what had taken the place: the
    slicer's item pressed was a click on the next page's chart. Laid over the drawing, a decomposition tree's controls, a Gantt's and the tabs
    of the reading views were known by their place in a list: with one more or one less, the click was their neighbour's.
- **Not a cause**, tried: the regions of the page while it is drawn (the page drawn before keeps its own), a press and a release in one frame.
- **Done.** `crates/ui/src/press.rs`, once for the whole window: what a frame takes over 0.1 s while something is held is added to the time a click
  may last, and the window asks for a frame every 50 ms meanwhile, to tell a hand that holds from a window that is late; what is under the
  pointer is noted at the press, before anything new is taken in, and the click is that. The controls and the tabs are known by their words, their
  category and their page.
- **Measured** (2026-12-30, Linux, 4 cores, Chromium 159, a synthetic report of two pages, a press of 60 ms). Clicks lost on the button, of 24 for each
  line, four browsers at once and the page's thread six times slower; none was counted twice:

  | | 0.16.0 | Now |
  |---|--:|--:|
  | mouse, 0 ms on the button before the press | 8 | 0 |
  | mouse, 16 ms | 11 | 0 |
  | mouse, 60 ms | 7 | 0 |
  | mouse, 200 ms | 9 | 0 |
  | mouse, 1,500 ms | 0 | 0 |
  | finger | 13 | 0 |

  A slicer's item lost 2 of 24 with the mouse, now none; a chart's column and a table's cell lose none now. With the page's thread at its own speed none was lost, before
  or since, four browsers at once: the first page here takes 0.1 s to draw. Now also on a quiet machine, 20 of each: none lost.
- **Tests**, each seen failing without its part: `the_first_click_counts_at_every_pace`, `a_click_belongs_to_what_was_pressed`,
  `a_press_held_or_let_go_elsewhere_is_no_click`, `a_tab_pressed_is_the_one_shown` (`first_click_ui_tests.rs`),
  `a_control_pressed_acts_even_when_the_tree_gets_others_meanwhile`; in a browser, `the_first_click_counts` (`browser_control/clicks.rs`).
- What is left: [G1225](#g1225-clicks-on-a-late-window-what-is-left-2026-12-30-closed-2026-12-31).

### G1195. A test of nested items ended the program once on Windows (2026-12-30, closed 2026-12-30)

- **What.** On GitHub's Windows machine, at d98124b0c, `preview::general::batch::hostile_tests::an_item_within_itself_ends_in_words` ended with "ABORT, code 0xc0000005, invalid access to memory location" after 2.7 s. It passed there some hours before, at 541b3380a, with the same evaluator.
- **Not explained.** On Linux it uses 24 KiB between two looks at the stack, of the 512 there were: frames would have to be twenty times larger. So the corrections of [G1194](../gaps-open.md#g1194-questions-that-could-end-the-program-by-their-stack-2026-12-30) may not be what it needs, and a run that passes proves little: it passed before.
- **Known.**
  - Its second question, the ring, always runs to its limit of 2 s. An end after 2.7 s is therefore likely at that limit or after it: the question stopped by unwinding, its frames let go of, or the process ending.
  - It took 30,000 to 39,000 parts of 16 MiB one after the other (Linux, four runs). By a debugger that counts them by who asks, half were to let go of a frame near the end of a part (3,782 of 7,574), the others to tell what an expression depends on
    ([G1196](#g1196-telling-what-an-expression-depends-on-takes-a-part-of-the-stack-each-time-2026-12-30-closed-2026-12-31)): not nearly all to let go, as was written here. On Windows `stacker` makes each a fiber (`CreateFiber`), all of whose stack is committed.
  - Nearly all were taken while the question ran, not while it unwound. Of 300 stops drawn from 1 to 2,000 ms under four limits of memory, one took a part in the middle of the unwinding: as rare as the end that was seen, which fits it and proves nothing.
  - Read and ruled out: the destructors of thread variables, which Rust's library keeps by fiber on Windows, are not run when a fiber is deleted, in 1.99.1 as in 1.100.1.
- **Done (2026-12-30, branch `claude/let-go-by-turns-016`).** A frame gives what it holds (the frames around, its filters, its maps) to `let_go` (`crates/data/src/m/held.rs`), which keeps a list of the thread past 32 one in another: no part is taken for it, whatever the depth.
  - Parts taken on Linux, before and now: the item 22 and 16, the ring 30,000 to 39,000 and 18,000 to 23,000 (its limit of 2 s ends it, so the count is of what it had time for). To let go: none now. While unwinding, over the same 300 stops: none now.
  - Time, on a build of the tests: the 25 tests of the plan's forms, eight runs of each by turns, take a median of 26.3 s of processor time before and 26.6 now (10.7 and 10.9 s of waiting), some 1 % more, less than between two runs of the same (26.0 to 27.5). The questions of the reports and of the members, three runs each, are level. No release build was timed.
  - Read, nothing changed: the other nests of the plan (its expressions and tables, the parts of a filter, the orders of rows, the nodes of an expression computed whole) are let go of by calls, never through a part; their depth is that of what is written, a measure being translated once past 8 deep.
  - Tests: `frames_held_in_every_way_are_let_go_of_by_turns` (100,000 frames on a stack of 256 KiB, when they end and while a stopped question unwinds; 2 parts each before), `a_question_stopped_at_any_moment_lets_go_where_it_is` (it failed before in one of 300 draws; its 10 everyday draws passed), and the count while unwinding in
    `an_item_within_itself_ends_in_words` (it was 0 before too).
- **Cause, proven on Windows (2026-12-30).** Four dumps of the test program, read with the names of its functions. The part of 16 MiB of the stack is full to its last byte, its last 1 MiB by one loop of calls, 2,343 times over: a frame, its filters, the frame those are of. The end falls into the first stack of the thread, which lies below, and what is written there is lost: hence an end that changed each time (an address that cannot be written, a tree of the test out of order, exceptions one in another).
  - A frame and the one it comes from were often under the same filters. Each left them to the other (`Rc::get_mut` finds two holders), and the last of the two let go of them after its own `drop`, by the way of the compiler: a call for each frame. Both versions of `drop` did it, the one that took parts and the one above.
  - Runs of the test on GitHub's Windows machine, five at once beside other tests: ended 2 of 400, 10 of 300 and 20 of 300 at 3d73ea836, 40 of 250 with the change above alone; none of 1,760 of a small program that only takes parts, which rules out `stacker`.
- **Corrected (2026-12-30).** The frames around are let go of first, then the filters where nothing else holds them (`Drop for Frame`, `crates/engine/src/preview_eval_batch_run.rs`). `frames_under_the_same_filters_as_the_one_around_do_not_fill_the_stack` ends by an overflow on the code before, on Linux too.
  - On Windows, five at once beside other tests: none of 528 runs ended, with some 2,700 parts taken by each ring.

### G1193. A donut or a pie of more than 60 details leaves slices out without a word, and its percentages are wrong (2026-12-30, closed 2026-12-30)

- **What.** Found by the checks before 0.16.0 (branch `claude/release-checks-016`), while the case of [G1192](#g1192-a-donut-or-a-pie-with-many-details-is-drawn-white-2026-12-29-closed-2026-12-30) was made smaller. A donut or a pie with a legend and details keeps the first 60 details of the visual. The others are neither drawn nor counted, and nothing says so: `bicraft-cli render` answers `"note": null`.
  The percentages are of the slices drawn, not of the whole, and a member of the legend whose details all come later is absent, from the legend too. The number in the hole is right.
- **Smallest case.** A table of 124 rows of value 1, `L` of two members, `D` of 62 members in each: 120 slices of 0.83 %, for 124 of 0.81 %. With 1,000 details, the even ones in `L0` and the odd ones in `L1`: 60 slices of 1.67 %, all of `L0`, for 1,000 of 0.10 %; `L1` is not in the legend; the hole says 1K.
- **Cause.** Since the details are drawn (541b3380a, G1182), each is a series, and `chart_data` keeps `MAX_SERIES` = 60 (`crates/render/src/data.rs`). The line "series not drawn" of the other charts is for `SERIES_KINDS` (`crates/render/src/lib.rs`), where pies and donuts are not. 0.15.2 was wrong too: on the page of the speed suite, 12 regions and 9 quantities, it draws 4 slices of 25 %.
- **Left.** To fix: a slice for each row up to a limit of its own, or at least the line, and shares of the whole. What Power BI Desktop does past so many details was not seen. The HTML viewer's page was not looked at.
- **Effort.** S (estimated). **Priority.** P1: a share that is wrong, without a word.
- **Closed 2026-12-30** (a6b405f53): up to 1,000 details are drawn, each with its share of the whole, and past that a line says how many are not (`MAX_DETAILS`), in the renderer and the viewer's page; `a_pie_of_many_details_gives_each_its_share`.

### G3. Conversions are not reachable (M3.3) — fixed

- **Status.** Fixed on 2026-10-14 (`crates/engine/src/convert.rs`). `file.save_as` infers the
  target from `format` or the extension and converts; `file.convert {from, to}` (MCP `convert`,
  CLI `bicraft convert IN OUT`) does the same without touching the open file:
  - PBIX → PBIP (TMDL/TMSL, PBIR or legacy report, `.pbi/cache.abf` from the `DataModel` so
    Desktop opens it with data), PBIX → PBIT, PBIT ↔ PBIP, PBIP TMSL ↔ TMDL, PBIP → PBIX when the
    project has `cache.abf` (refused with the reason otherwise, and for PBIT → PBIX);
  - a legacy report stays legacy unless `report_format: "pbir"`; legacy-only keys are translated
    (phone layouts → `mobile.json`, bookmarks metadata) or dropped with a warning naming them, on
    every PBIR write (`file.save`, `project.new`, conversions) and in `report.validate`;
  - the model diagram and `StaticResources/` / `CustomVisuals/` are carried; dropped parts are
    listed in `warnings`; MAX_PATH guard on project targets.
  Desktop 2.158 opened all 13 conversions tried with the full model (`pbix-package.md` §10).
  Found on the way and fixed: models from a PBIX carried `isAvailableInMDX` (refused by Desktop
  in TMSL/TMDL; since 2026-10-14 the metadata reader produces TOM's `isAvailableInMdx`, the
  structural writers read either spelling, and the engine's write-time rename is gone), and the
  TMDL writer put `valueFilterBehavior` after `dataAccessOptions`.
- **Left.** A PBIR report cannot
  be turned into a legacy layout. A project whose model differs structurally from its
  `cache.abf` cannot become a PBIX until Desktop refreshes the cache.

### G4. DAX validator false accepts — fixed

- **Status.** Fixed on 2026-10-13. The 14 false accepts left in the 631-entry corpus are gone, and
  the corpus grew to 917 entries, all recorded with the engine: 916 agree, 1 false accept
  (`NONVISUAL` on a filter that covers non-group-by columns), 0 false rejects. The oracle test now
  asserts ≥ 99% agreement and no false reject. The new rules are listed in `docs/dev/dax-oracle.md`
  §"Results":
  - unknown functions are errors against a model; reserved words
  - `WEEK` intervals and `dates` arguments
  - `GROUPBY`/`CURRENTGROUP`
  - window relations and clauses
  - natural joins and calculated-table column names
  - `CALENDARAUTO`
  - query cycles
  - comparisons of incompatible types in calculated columns, tables and queries
  - multi-section argument order

  2026-10-14: `SUM(Typed[N])` was a false accept found in Desktop. The reserved-word list only
  had DAX function names and keywords; the engine also reserves its MDX/DMX keywords (`Typed`,
  `Type`, `Status`, `Name`, `Key`, `ID`, `Version`…), 568 words in all, and most of them refuse a
  bare table reference too. The validator now errors in every place the engine does, with a hint
  to quote the table, and the writers (`dax.rename`, engine messages) quote these names.
  24 `keyword-names` oracle entries agree.

  The rest of this entry is the state before the fix.
- **What.** The last recorded oracle run is in `docs/dev/dax-oracle.md` "Results". On a corpus of 583
  expressions:
  - definitions: 91.8% agreement (535 of 583), 48 false accepts, 0 false rejects
  - including evaluation: 88.0% agreement, 70 false accepts

  `ROADMAP.md` (M6.3) and `crates/dax/tests/oracle.rs` give a later figure: 97.6% agreement,
  0 false rejects, and a test floor of 96%. `dax-oracle.md` has not been updated to match (G28).
  The 48 recorded false accepts, by theme:

  | Theme | Count |
  |---|---|
  | Argument kinds and keyword values (`COUNTROWS(column)`, `MAX(table)`, `DATEADD` interval, `GROUPBY` aggregation, `USERELATIONSHIP`, …) | 8 |
  | `RELATED` in the wrong direction, or to an unrelated table | 7 |
  | Table shape (tuple width, `UNION` width, `IN` width) | 6 |
  | Duplicate column names from table functions | 5 |
  | Variables (redefinition, function name as variable name, `var[column]`) | 4 |
  | Unknown functions reported only as warnings | 3 |
  | CALCULATE boolean filter without a column | 3 |
  | Window functions (`PARTITIONBY`/`ORDERBY` placement) | 3 |
  | Other (empty argument, unquoted `Date[Date]`, `CALENDARAUTO` without a date column) | 3 |
  | Row context (column not in a one-column `VALUES`; bare column as a calculated table) | 2 |
  | Table-constructor column names; `SUMMARIZE` by an unrelated column | 2 |
  | Cycles (context transition in calculated columns; between query measures) | 2 |

  By role, the weakest is calculated tables: 80.0% agreement.
- **Why it matters.** A false accept lets an invalid expression through. The user only finds out
  when Desktop rejects the file.
- **Where.**
  - `crates/dax/src/typecheck.rs`
  - `crates/dax/src/binder.rs`
  - `crates/dax/src/query.rs`
  - work list: `docs/dev/dax-oracle.md` §"Work list"
- **Effort.** M overall. Most themes are S on their own.
- **Depends on.** Nothing.

### G5. Validation cost grows quadratically with the number of measures (benchmark hot spot #1) — fixed

- **Status.** Fixed on 2026-10-13. `model.validate` on 100 / 1,000 / 10,000 measures now takes
  11 / 33 / 216 ms on Windows and 9 / 35 / 197 ms on WSL, and `validate-model` on the
  10,000-measure model takes 0.3 s end to end ([benchmarks](benchmarks-log.md)).
  - `bicraft_dax::ModelIndex` hashes every table, column and measure name once (upper-cased,
    first match wins, as the scans did). The binder, the type checker and `deps::dependencies`
    look names up through it; `binder::measure_index` is gone.
  - `bicraft_dax::Validator` holds the index and a type cache for one borrowed, immutable model.
    The cache keeps only *exact* types: those inferred without reaching a cycle or the
    16-object nesting budget, so they do not depend on which object asked first. Long chains
    are typed bottom-up by retrying from the objects where the budget ran out. Objects whose
    dependencies reach a cycle are still inferred per expression, as before.
  - `model.validate` (and so `Session::snapshot`) and the `broken` check of renames and removals
    use one `Validator` per model. Cycle diagnostics are matched to objects through a map.
  - `Context`, `validate` and `validate_as` are unchanged and still scan: building an index for
    one expression costs more than it saves.
  - Diagnostics are identical. Result types are identical except at the end of chains deeper
    than 16 measures, where `validate_as` gives up and reports a variant while the validator
    gives the exact type. `crates/dax/src/tests_validator.rs` (generated models with chains,
    cycles, duplicate names and hostile nesting, validated in both orders), the oracle corpus
    (`validator_matches_per_expression_validation`) and the engine test
    `whole_model_pass_matches_per_object_validation` compare both paths.
  - Left as is: `dax.validate` against a large model still scans per expression (about 15–25 µs
    against a 1,000-measure model); a session-level `Validator` would need invalidation on edits.
- **What (before the fix).** `model.validate` timings:

  | Measures | Time |
  |---|---|
  | 100 | 11–15 ms |
  | 1,000 | 0.16–0.27 s |
  | 10,000 | 10.8–12.7 s |

  The CLI shows the same: `validate-model` on the 10,000-measure model takes 11 s. A `perf` profile on WSL puts
  about 84% of the time in `SemanticModel::measure`, which is a linear, case-insensitive scan over
  every table's measures (`crates/model/src/lib.rs`). The binder and type checker call it for
  every measure reference. The type checker also re-infers each referenced measure through its
  dependency chain for every object it validates, because its memo lives for one `validate_as`
  call (`crates/dax/src/typecheck.rs`, `infer_object`).
- **Why it matters.**
  - Enterprise models with 1,000–5,000 measures are common.
  - Every `measure.add`/`set` validates against the model, so editing one of those models gets
    slower too.
  - `dax.validate` against a 1,000-measure model runs at about 10,000 expressions/s, against
    about 200,000/s without a model.
- **Where.**
  - `crates/model/src/lib.rs` (`measure`, `table`)
  - `crates/dax/src/binder.rs`
  - `crates/dax/src/typecheck.rs`
  - `crates/engine/src/commands.rs` (`model_validate`)
- **Effort.** S. Build a case-insensitive name index once per validation pass and keep it in
  `Context`. Share the type memo across the objects of one `model.validate`.
- **Depends on.** Nothing. `Context` is public API, so add a field with a default.

### G6. Saving a PBIX re-compresses the whole `DataModel` (benchmark hot spot #2) — fixed

- **Status.** Fixed on 2026-10-14. `compress_datamodel` now defaults to
  `CompressionMode::Fast`: each 2 MiB chunk gets its own encoder, primed with the 256 KiB before
  it, lookup depth 1, run on up to 8 threads; the blocks are renumbered into one session, so the
  layout is still Desktop's single-threaded one. `Balanced` (Desktop's match search, parallel)
  and `Exact` (the old path, Desktop's bytes) remain. Output does not depend on the thread count
  or the platform. Compression went from 4–20 MB/s to 200–300 MB/s (≥ 1 MB inputs), and the
  32 MB-storage `write_model` from 11.0 s / 8.0 s to 0.88 s / 0.75 s (Windows / WSL); the part is <!-- perf-guard: ok (BIcraft before and after) -->
  2.5–4% larger than with `Exact`. Desktop 2.158 opens files written in each mode, with 1 to 15
  chunks (`docs/history/benchmarks-log.md` hot spot 2, `docs/formats/xpress9.md` §6). The decompression that
  then dominated the save (read, then verify) was made 4–6× faster on 2026-10-14: a fast
  decoder on up to 8 threads, and a parallel `verify_datamodel` (hot spot 5, `xpress9.md` §7).
  Option 3 below (reuse unchanged chunks) still applies.
- **Cause found.** The match finder's tables (about 28 MB) leave the caches past about 1 MB of
  input; the search is bounded, so the slowdown was cache misses, not an algorithmic blow-up.

- **What.** `pbix::write_model` decompresses the ABF, rewrites `metadata.sqlitedb`, re-packs, and
  re-compresses every byte with XPress9.

  | Case | Time |
  |---|---|
  | One added measure on a synthetic PBIX with 8 MB of storage | 1.4–1.6 s |
  | One added measure on a synthetic PBIX with 32 MB of storage | 8–11 s |
  | The 32 MB case through `bicraft run … --save` | 6–7 s |

  The XPress9 encoder runs at:

  | Input | Throughput |
  |---|---|
  | 1 MB synthetic | about 20 MB/s |
  | 16 MB synthetic | 5–7 MB/s |
  | 64 MB synthetic | 4–5.5 MB/s |

  The cost per byte grows with the input size.

  The README figure, 55–120 MB/s, was measured on 4 MiB inputs. In the `perf` profile, 66% of the
  save is in `Encoder::lookup`, the LZ77 match finder. Decompression runs at 140–200 MB/s.
- **Why it matters.** Real `DataModel` parts of 100–500 MB would take tens of seconds to minutes
  per save, which makes the edit loop on a real PBIX slow.
- **Where.**
  - `crates/xpress9/src/enc_lz77.rs`
  - `crates/xpress9/src/datamodel.rs` (`compress_with_plan`)
  - `crates/pbix/src/lib.rs` (`write_data_model`)
- **Effort.** M–L. The options are:
  1. Find out why throughput drops on larger inputs (hash chains, window handling).
  2. Write Desktop's multithreaded framing, so chunks can be compressed in parallel.
  3. Copy the compressed chunks that come before the first changed byte. This needs the encoder
     state at a chunk boundary.
- **Depends on.** For option 2, G17: which framings Desktop accepts.

### G7. No undo or redo; `batch` is not transactional (M1.6)

- **What.** A failed step in `batch` (MCP) or `bicraft run` leaves the earlier steps applied, and
  there is no undo stack (`docs/dev/mcp.md`).
- **Why it matters.** Agents make mistakes. Without a rollback, the only way back is to reopen the
  file and lose every unsaved edit.
- **Where.** `crates/engine/src/lib.rs` (`Session::batch`), `crates/mcp/src/tools.rs`.
- **Effort.** M. Snapshot-based undo is simple, but a session can hold a multi-GB package, so the
  model and report need cheap snapshots or inverse commands.
- **Depends on.** Nothing.
- **Status: done (M1.6).** `edit.undo` / `edit.redo` / `edit.history` keep a bounded history of
  shared snapshots (last 100 steps or ~256 MB; `crates/engine/src/history.rs`), and `batch` /
  `bicraft run` are atomic by default (rollback of model, report, flags, history and a replaced
  open file; files written by saves stay). Not covered: undoing file writes.

### G9. Reader fuzzing (M7.3) — done

- **Status.** Done on 2026-10-13 ([fuzzing.md](fuzzing.md)). Every reader below has a stable-Rust
  smoke test (`crates/<crate>/tests/fuzz_smoke.rs`, run by `cargo xtask ci` on Windows and Linux)
  and a cargo-fuzz target under `fuzz/` (nightly, Linux), on the same input encodings; the MCP
  request handler has one too. Campaigns of about 105M executions found no crash; findings F1
  (TMDL fence round trip) and F2–F4 (allocation caps) are fixed with regression tests. F5 (TMDL
  writer emitting JSON keys as property lines, found by a 100 000-input smoke run) was fixed on
  2026-11-04.
- **What (original).** The fuzz targets for every hostile-input reader were 🔄:
  - PBIX/OPC
  - XPress9
  - ABF
  - SQLite
  - VertiPaq
  - TMDL
  - TMSL
  - PBIR
  - legacy layout
  - DAX
- **Why it matters.** "Never crash" is a project rule, and users open files from anywhere.
- **Where.** `fuzz/` and per-crate fuzz tests.
- **Effort.** M.
- **Depends on.** Nothing.

## P2

### G155. Desktop interoperability, second pass (2026-12-04, closed 2027-01-01)

- **Status.** Done. Five differences between Power BI Desktop
  2.160.1151.0 (Store, French UI) and BIcraft's drawing of the portfolio, finance and plant
  templates, each reproduced on variants of the templates' visuals opened in Desktop as a black
  box.
- **Done (2026-12-04).**
  - A stacked bar or column chart reads `labelPosition` `'OutsideEnd'` as the segment's centre;
    BIcraft draws it there ([formats/chart-labels.md](../formats/chart-labels.md#stacked-charts-have-no-position-outside-the-segments)).
  - A label inside a column keeps 8 px of margin and is cut with an ellipsis past it, as
    Desktop cut "88,5%" in 33 px columns ([formats/chart-labels.md](../formats/chart-labels.md#inside-labels-keep-a-margin-to-the-columns-edges)).
  - 100 % stacked bar and column charts draw their labels white at 10.8 px whatever the file
    sets ([formats/chart-labels.md](../formats/chart-labels.md#100--stacked-charts-draw-their-labels-white)).
  - A BIcraft (spec) visual lower than about 17 px is drawn pushed down and cut, as Desktop
    draws it ([formats/spec-visual.md](../formats/spec-visual.md#short-containers-desktop-216011510-2026-12-04)).
  - The Gantt: member colours from `row` entries with a data selector, `bar.color` only with
    its switch, progress as a light veil, no bar on category rows, the time line from the first
    date to the last with the primary unit on two rows unless the secondary is `none`, centred
    labels, every column at the default column width, 12 pt headers, and without a saved sort
    the tasks by category then name ([formats/gantt.md](../formats/gantt.md#what-desktop-2160-draws-black-box-2026-12-04)).
  - The templates' own files: the finance bridge's totals have white labels on black, the plant chart `labelPrecision` 0,
    the KPI bars 20 px, and the portfolio's Gantt the settings of
    [formats/gantt.md](../formats/gantt.md#what-desktop-2160-draws-black-box-2026-12-04) (read in the files on 2026-12-24).
- **Done (2027-01-01, branch `claude/power-bi-visuals-drawn`)**: columns wider than `columnPanel.width` scroll under their list by a bar, the mouse or the keyboard; binding the start of a Gantt
  sorts it by that start, as Desktop's Build pane does (`visual_props::gantt_sort`).
- **Effort.** S.

### G846. Ranks and members written in ways the engine does not recognise (2026-12-26, closed 2026-12-31)

- **What.** [G833](#g833-what-the-added-forms-of-questions-showed-of-the-engine-2026-12-26-closed-2026-12-31) made the ranks within groups, and the members without a row, fast in the ways listed in
  [storage-engine.md](storage-engine.md#ranks-within-groups-preview_eval_arrangedrs-preview_eval_amongrs-2026-12-26-g833-g846). The answers of the others are right; they take the time they took.
- **Left**, seen on the drawn models or read in the code:
  - **An aggregation other than a count over the rows of the group**: `SUMX(FILTER(t, [g] = EARLIER([g])), [v])` (the share of a group, a running total), `MAXX`, `AVERAGEX`, over a table variable, read the table for each row. S to M.
  - **A rank whose table is not a variable**: `RANKX(FILTER(ALL(…), …), …)` is another path ([G805](#g805-ranks-among-kept-members-and-the-members-ahead-compared-one-by-one-2026-12-25-closed-2027-01-01)); `COUNTROWS(FILTER(SUMMARIZECOLUMNS(…), …))` written twice is not. S.
  - **`FILTER(VALUES(k), NOT k IN CALCULATETABLE(VALUES(Fact[k]), …, ALL(Dim)))`**: the list is made again for each member, past 8 s for a million of them. `EXCEPT` and `ISEMPTY` are fast. S.
  - **`SUMX(VALUES(k), IF(ISBLANK([Sales]), 1))`**: 0.16 s for a million members where `COUNTROWS(FILTER(…))` takes 6 ms. S.
  - **A window function in a measure, or `OFFSET` beside each row**: some 4 to 9 µs a cell or row, spent on telling which arrangement is the cell's: 0.6 s for 130,000 rows. The cells of a visual could be ranked together, as
    `ADDCOLUMNS` does. M.
  - **A window function inside a row context whose relation reads the filters** (`RANK` over `SUMMARIZE(Sales, …)` in `ADDCOLUMNS`) sorts it for each row. S to M.
- **Where.** `crates/engine/src/preview_eval_among.rs`, `preview_eval_arranged.rs`, `preview_eval_absent.rs`.
- **Effort.** Given at each point (estimated). **Priority.** P2.
- **Done (2026-12-31, branch `claude/cells-asked-together`).** The six wordings asked again of the plan by blocks, 100,000 members over 1,000,000 rows, 4 threads: a share of the group in a table variable 35 ms, a rank of a filtered table 62, `NOT … IN` a table made for each member 24, blanks counted by `IF(ISBLANK(…), 1)` 12, `OFFSET` in a measure 75,
  and a window over `SUMMARIZE(Sales, …)` in `ADDCOLUMNS`, which did not end over 1,000 members, 92. The last was corrected; the others were right already. Test: `a_table_that_is_one_for_every_cell_is_made_once`.

### G1168. Long tables of 10 million rows that 0.15.2 shows and 0.16.0 refuses, and what else is slower (2026-12-29, closed 2026-12-31)

- **What.** Seen when the figures of the release note were measured on the code that ships (bc7800e0), beside 0.15.2 (af10cd9cb), on four new files; the times are in [since-0-15-2.md](../releases/since-0-15-2.md#what-is-slower). Nothing of the engine was changed.
  1. **A sum made row by row, beside a column of the facts.** The table `Calendar[Date]`, `Kind[Name]` (31,101), `Channel[Name]` (16), `Orders[Value 2]` (nearly all different), `[First]`, 10 million rows. With `First = SUMX(Orders, Orders[Value 1] * 1.1)`: "more than 5000000 combinations of grouping values to evaluate" after 11.9 s; 0.15.2 shows it in 1.7 s.
     With `SUMX(Orders, Orders[Value 1])` 1.4 s, `SUM(Orders[Value 1]) * 1.1` 0.9 s, `SUM(Orders[Value 2])` or `COUNTROWS(Orders)` 0.2 s: so the product inside the iterator is what takes the first rows off their way. The refusal is older than the lots of the day (669c963c refuses after 7 s); it comes twice as late since what aa9880e1 holds beside it (built alike without link-time optimisation: 7.5 to 8.2 s for 13.2 to 14.0).
     The refusal costs the gestures that follow: a save 13 s for 3.2, a refresh 16 for 6.5.
  2. **The rows themselves at the opening of a large file.** One table without any other, 10 million rows: `Number` (one for each row), `Opened`, `Town`, `Note` (a long text, one for each row), `SUM(Ticket[Cost])`. "the measures take longer than the preview allows" when the last visual is reached, 11.7 to 13 s after the opening; the refusal is kept, `visual.refresh` gives it again at once. 0.15.2 shows the table 16.5 s after
     the opening. Asked once the file is open under another measure, the same table takes 1.2 to 1.5 s: the time goes on what is made ready the first time. This morning's code refused it too.
  3. **A change since last year in a matrix**, `DIVIDE([Total] - [Last year], [Last year])` by 25 ranges and 4 years, with `Total = SUMX(Sales, Sales[Amount] * 1.1)` over 10 million rows: 1.17 s for 0.39; 1.0 to 1.2 on this morning's code.
  4. **A rank counted by hand**, `VAR me = [Total] RETURN COUNTROWS(FILTER(ALL(Customer[Customer]), [Total] > me)) + 1` ([G805](#g805-ranks-among-kept-members-and-the-members-ahead-compared-one-by-one-2026-12-25-closed-2027-01-01)): stopped after 30 s over 100,000 customers, in 0.15.2 too; the former engine (`BICRAFT_BATCH=0`) answers in 0.14 s. Over 31,101 members 0.9 s each time it is asked,
     for 0.09 by the former engine. The plan by blocks compares each member with every other. (Tried beside a build: orders of size.)
  5. **`RANK` in a measure over two columns**, `RANK(SKIP, ALL(Customer[Customer], Customer[Segment]), ORDERBY([Total], DESC), PARTITIONBY(Customer[Segment]))` by customer and segment, 100,000 customers: stopped after 30 s in both versions ([G846](#g846-ranks-and-members-written-in-ways-the-engine-does-not-recognise-2026-12-26-closed-2026-12-31)). The same ranks over a variable of the query take 0.02 to 0.1 s.
  6. A save of Readings after a changed measure, 10 million rows: 2.8 s for 2.1. Not looked for.
- **Where.** `crates/engine/src/preview_eval_first.rs`, `preview_eval.rs` (`CANDIDATES_CAP`) for 1; the ways of `preview_eval_ahead.rs` by blocks for 4. Read from the messages, not from a profile.
- **Measured again (2026-12-29, branch `claude/note-figures-016`, on 541b3380).** Four files made anew with programs that are kept (`oracles/gestures`; the generators of the first ones were not): no visual that 0.15.2 shows is refused, in seventeen gestures, three times. The table of point 1 shows with `SUMX`, its relationship to the kinds filtering both ways or one way: 1.5 s after the change on 10 million rows, for 4.3 in 0.15.2.
  That of point 2 shows at the opening (every visual after 4.3 s, for 19). Point 3: the gestures of Sales are 3 to 9 times quicker than in 0.15.2. So 1 to 3 are done on these files; the first files themselves are lost. Point 6 is not slower where the changed measure leaves the table small enough; where not, [G1184](#g1184-a-table-that-both-versions-refuse-is-refused-ten-to-fifty-times-later-than-in-0152-at-each-change-2026-12-29-closed-2026-12-30). Left: 4 and 5, not tried again.
- **How it was measured.** `bicraft-cli mcp --view`, a wait ends with the first snapshot in which every visual has its answer; one wait of each at least three times by turns, but points 1 (the other wordings), 4 and 5, asked once or twice. The files: Sales (2,000 products, 200 stores, 100,000 customers, 4 years), Readings (500 sensors, 3 years), Tickets, and Drawn, seed 402312, drawn after the build.
- **Not tried.** Windows, macOS, the desktop window, more processors: point 2 depends on the speed of the computer.
- **Effort.** 1: M, 2: M, 3: S to M, 4: S to M, 5: M (estimated). **Priority.** P2 for 4 and 5, which 0.15.2 stops too (P1 for 1 and 2 until they were corrected).
- **Done (2026-12-31, branch `claude/cells-asked-together`).** Points 4 and 5, 100,000 customers over 1,000,000 rows, 4 threads: the rank counted by hand 66 ms, `RANK` in a measure over two columns 51 ms, where both were stopped after 30 s. The customers were put in order again for each cell, though they are the same for all of them ([how](batch-evaluation.md#rows-between-two-limits), "A table that is one for every cell").
  Test: `a_table_that_is_one_for_every_cell_is_made_once`.

### G1192. A donut or a pie with many details is drawn white (2026-12-29, closed 2026-12-30)

- **What.** Found by the check of the window's speed before 0.16.0 (branch `claude/release-checks-016`), looking at the page it draws. In a donut or a pie with a legend and details, the ring loses its colours when there are many slices: it is drawn in the colour of the background, with its labels around it.
  0.15.2 drew one detail for each member of the legend, so too few slices, but in colour. In the window, the pictures and the PDF, which share the renderer.
- **Smallest case.** A donut 320 by 320, legend `L` and details `D`, two details of value 1 for each `L`; pixels in colour in the picture of `bicraft-cli render`: 100 slices 6,443, 300 slices 4,880, 600 slices 1,869 (pale), 1,000 slices 564 (white, the labels' leaders and the legend are left). The page of the speed suite (500 products, 12 regions) shows it too.
- **Cause.** `pie_chart` in `crates/render/src/parts.rs`, since 541b3380a (G1182): between two slices of one legend member it draws a line of 1 pixel in the colour of the background, whatever the width of the slices. When a slice is about a pixel wide on the ring or less, the lines cover it.
- **Left.** To fix: no line where the slices beside it are narrower than some pixels at the outer edge, with a test that counts the pixels in colour of such a ring.
- **Effort.** XS (estimated). **Priority.** P2: no figure is wrong, but the drawing says nothing.
- **Closed 2026-12-30** (5547c75a9): the lines that part slices of one colour are left out where a slice is under 4 pixels (`MIN_PARTED`), in the renderer and the viewer's page; `a_donut_of_many_details_keeps_its_colours`.

### G11. PBIR schemas are re-parsed on every validation (benchmark hot spot #3) — fixed

- **Status.** Fixed on 2026-10-14. Each vendored schema is compiled once per process into a node
  arena (`$ref`s as ids, sorted properties, compiled patterns, messages and pointers built only
  for issues), cached per root file. `validate_documents`: real sample 22–38 → 10–13 ms,
  bench report 100 pages 131–157 → 80–88 ms; the first call in a process costs 1–2 ms more
  (`benchmarks-log.md` hot spot 3).

- **What.** Each call to `validate_documents`, and so each `report.validate`, builds a new schema
  `Store`. That store parses the vendored JSON Schemas again (`crates/pbir/src/validate.rs`,
  `crates/pbir/src/schema.rs` `Store::load`). In the edit-loop profile, most samples are in
  `serde_json` map building and SipHash.

  | Case | Time |
  |---|---|
  | `report.validate` on a 1-page report (26 files) | 3–7 ms |
  | `report.validate` on a 10-page report | 15–26 ms |
  | `report.validate` on a 100-page report | 160–250 ms |
  | Edit loop (`measure.add` → `file.save` → `report.validate`), per iteration | 22–57 ms |
- **Why it matters.** Agents validate after each edit, so this cost lands in every iteration of the
  edit loop.
- **Where.** `crates/pbir/src/schema.rs`, `crates/pbir/src/validate.rs`.
- **Effort.** S. Parse once into a `OnceLock<Store>`, and use a cheaper hasher for the schema maps.
- **Depends on.** Nothing.

### G13. Legacy layout → PBIR fidelity

- **Done (2026-10-15).** Desktop 2.158's own legacy → PBIR conversion is the oracle
  (`legacy-layout-bb.md`): `cargo xtask layout-oracle` generates 8 legacy reports of our own
  (visual types, formatting and conditional formatting, sorts, filters of every level and type,
  page settings and bindings, bookmarks, groups, phone layouts, themes, settings, report
  measures, a custom visual), `tools/layout-oracle/run.ps1` has Desktop upgrade each one on save
  (UI Automation, no setting changed), and `crates/engine/tests/layout_oracle.rs` (local only)
  compares `file.convert` with Desktop's `definition/` file by file. 51 differences (besides
  `$schema` versions) found and fixed, now 0; Desktop's rules are in `legacy-layout-bb.md`
  (theme version table, settings defaults, object descriptors, group flattening without the
  stylable header, drill `active` flags, cached display names, `reportExtensions.json`, …).
- **What is left.**
  - Phone formatting: Desktop carries neither inline `mobileObjects` nor our guess of
    `mobileState.json` into `mobile.json`; its real legacy source is Unknown.
  - Visual and container formatting objects are not filtered by Desktop's descriptors; Desktop's
    garbage collection of unreferenced image resources is not reproduced (§11.9).
  - `filterExpressionMetadata` and multi-column cached display names stay unmapped.
  - The report model has no typed place for bookmarks metadata, `mobile.json` or
    `reportExtensions.json` (they ride in `Report.resources` / `legacy:` keys), and no
    `Position::angle`.
  - No real (non-synthetic) legacy/PBIR pair has been compared.

  Sources: `legacy-layout-bb.md`, `pbir.md` model notes.
- **Why it matters.** Converted reports may lose details that Desktop would keep.
- **Where.** `crates/layout-bb`, `crates/report`.
- **Effort.** M.
- **Depends on.** A real legacy/PBIR pair (local only).

### G15. Renames and removals do not rewrite DAX — fixed

- **Status.** Fixed on 2026-10-14.
  - `table.rename`, `column.set` / `column.rename` and `measure.set` / `measure.rename` rewrite
    every DAX expression that references the object (`bicraft_dax::rename`,
    `crates/engine/src/dax_rename.rs`): measures, calculated columns and tables (field
    parameters' `NAMEOF`), row filters, KPI expressions, dynamic format strings, detail rows,
    calculation items and selection expressions, report-level measures (and their entity). Only
    resolved references change; strings, comments and the rest of the text keep their bytes.
    Result: `dax_rewritten`, `dax_not_rewritten` (does not parse, or a variable would capture the
    new table name); `update_dax: false` opts out.
  - `table.remove`, `column.remove` and `measure.remove` are refused while DAX uses the object,
    with the list; `force: true` removes it and leaves the expressions (`used_by`).
  - M expressions are not rewritten (Desktop does not either). Visual calculations name fields
    by `nativeQueryRef`, which renames keep.
  - Checked with Desktop 2.158: a PBIP with measures, calculated columns and two RLS roles,
    renamed by BIcraft (a measure, two columns, two tables), opens and every measure, calculated
    column and row filter evaluates to the original's values. Desktop resolves
    `'Product'` to a variable named `Product` when one is in scope (so quoted names are not
    rewritten there; the validator applies the same rule since 2026-10-14, checked with 26 oracle
    entries, `docs/dev/dax-oracle.md`).
  - Compared with Tabular Editor 2.29's formula fix-up (the stand-in for Desktop's own rename),
    on the same renames against the same model: identical text for every measure, calculated
    column and row filter, except that the fix-up renamed a variable shadowing the old table name
    (`VAR Product = 3 RETURN Product + COUNTROWS('Product')` became
    `VAR 'Item' = 3 RETURN 'Item' + COUNTROWS('Item')`, which does not parse); BIcraft leaves it.
    Both quote a reserved new name (`Item[x]` → `'Item'[x]`).
  - Since 2026-10-14 renames also follow (`crates/engine/src/rename_refs.rs`, result
    `metadata_updated`): perspective members, culture translations, linguistic metadata
    bindings, calculated table columns' `sourceColumn`, column properties naming a table or column
    (variations, `alternateOf`, grouping columns) and calendars. User-defined function bodies are
    rewritten like any DAX (parameters shadow tables). `measure.move` rewrites
    `OldTable[Measure]` qualifiers (model and report-level DAX) and moves the measure's
    perspective, translation and linguistic entries. A PBIX metadata save keeps a renamed
    measure's row (matched by lineage tag, or as the only renamed measure of its table), so its
    perspective and translation rows follow. Removals drop the perspective members they leave
    behind (`crates/engine/src/perspectives.rs`, result `perspective_entries_dropped`).
  - Since 2026-10-14 (later):
    - `NAMEOF` is evaluated (`crates/engine/src/preview_eval_nameof.rs`), spelled as the engine
      prints it (64 `nameof-*` entries recorded with Desktop 2.158's engine in
      `crates/engine/tests/table_functions/expected.json`: `'Table'[Column]`, measures qualified
      by their home table, components and escaping, the refused forms). A structural PBIX save
      after renaming a measure or column a field parameter names re-evaluates the parameter
      table (the replaced table keeps its group-by column, `ParameterMetadata` and sort-by).
    - Calculated-table columns with an inferred name follow their source column's rename, as the
      engine's own rename (TOM `RequestRename`) does: `Amount` → `Net`, `Sales_Amount` → `Sales_Net`
      for an unnamed `SELECTCOLUMNS` column (and on a table rename), transitively through
      calculated tables built on them, with the DAX that references them (`inferred_renamed` in
      the result, `crates/engine/src/rename_inferred.rs`). Renaming an inferred column by hand
      makes its name explicit. Saved into a PBIX as well (inferred names stay inferred, source
      columns follow); a PBIX built by the engine, renamed this way by BIcraft, ImageLoads into
      the engine (DBCC passes) with the same names and values as the engine's own rename.
    - Linguistic metadata entity keys generated from the names (`sales.amount`) are renamed with
      their bindings, and relationship roles targeting them follow. The engine does not touch
      linguistic metadata (checked), and Desktop's own rewrite was not observed: keys follow the
      schema convention (lower case, white space as `_`); other keys stay.
- **Left.**
  - Desktop's linguistic schema rewrite on rename is assumed, not observed (generated terms are
    left as they are).

### G18. PBIR and PBIP acceptance questions — fixed

- **Status.** Fixed on 2026-10-14, checked with Power BI Desktop 2.158.1304.0 on projects BIcraft
  generated (opened, saved through the Save button, files compared):
  - page folder name ≠ `name`: opens; on save the folder keeps its name;
  - a page missing from `pageOrder`: opens (listed last); on save Desktop adds it to
    `pageOrder`. `validate_documents` no longer reports it;
  - empty `themeCollection`: opens; saved unchanged (`{}`);
  - `.pbip`, `definition.pbism` and `definition.pbir` are rewritten on save in the V1 form, without
    `$schema` (CRLF, as every file Desktop saves);
  - `definition.pbir` declaring `definitionProperties` 1.0.0 with `version` 4.0: opens;
  - Desktop writes U+2028 as `
` and non-ASCII text raw (UTF-8); we write both raw and
    Desktop reads that.
  - The validator now covers every keyword the vendored PBIR and theme schemas use, and the rest
    of draft-07 except `$id` base changes; patterns run on a small ECMA-262 engine (coverage
    table in `pbir.md` §Validation). Unsupported pattern syntax still passes, but no vendored
    pattern uses it.

- **What.** Whether Desktop:
  - requires page and visual folder names to equal `name`
  - tolerates pages that are missing from `pageOrder`
  - accepts an empty `themeCollection`
  - rewrites `.pbip`/`.pbism` back to V1 without `$schema`

  Also open:
  - U+2028 and U+2029 are written raw.
  - The precedence of PBIP `version` over `$schema` is unknown.
  - The JSON Schema validator implements a subset; unknown regex patterns pass.

  Sources: `pbir.md`, `pbip.md`, `pbix-package.md`.
- **Why it matters.** Without these answers, a report BIcraft accepts may be one Desktop
  rejects.
- **Where.** `crates/pbir`, `crates/pbip`.
- **Effort.** S each.
- **Depends on.** The Desktop oracle.

### G20. Runtime-only DAX errors are not reported — fixed

- **Status.** Fixed on 2026-10-13. Run-time errors that can be told statically are reported as
  warnings, with codes starting with `runtime-`:
  - comparisons of incompatible types
  - text that does not convert
  - several rows used as a value
  - literal arguments out of a function's domain
  - aggregations of text
  - non-date `dates` columns
  - non-boolean row filters
  - (2026-10-14) a `SUMMARIZECOLUMNS` expression that is a column's `VALUES`/`DISTINCT`/`ALL`
    when the group-by columns do not determine that column
  - (2026-10-14) a filter modifier a measure's definition accepts but evaluation refuses

  They never make an expression invalid. There are two exceptions. Incompatible comparisons are
  errors in calculated columns, calculated tables and `EVALUATE` statements, where the engine
  rejects them at definition. Misplaced filter modifiers are errors in `EVALUATE` statements. The
  corpus now has 110 such entries and 109 are flagged. No `runtime-*` warning fires on an entry
  the engine evaluates; the oracle test asserts it. Details in `docs/dev/dax-oracle.md` §"Results".

  The rest of this entry is the state before the fix.
- **What.** In 22 corpus entries, the engine accepts the definition but evaluation fails:

  | Kind | Entries |
  |---|---|
  | Types | 12 |
  | Implicit coercion | 4 |
  | Time intelligence | 2 |
  | RLS | 2 |
  | Table constructor | 1 |
  | Window | 1 |

  Examples: implicit conversions, a multi-value `VALUES` used as a scalar, a non-boolean RLS
  filter. BIcraft could report these as warnings (`dax-oracle.md`).
- **Why it matters.** Users find these errors only when a visual fails to render.
- **Where.** `crates/dax/src/typecheck.rs`.
- **Effort.** S–M.
- **Depends on.** G4, the same corpus.

### G173. A slicer's items are not in the accessibility tree (2026-12-18, closed 2026-12-18)

- **Found** while making slicers scroll (G165, #35): a slicer's items are drawn into the page's
  image with hit regions, not widgets, so a screen reader hears neither them nor their checked
  state, and the keyboard cannot reach them (Ctrl+Right enters a visual's data points, its
  `select` regions, not a slicer's `slicer_toggle` ones). Their scroll bar is in the tree and
  scrolls by the keys.
- **Status.** Closed 2026-12-18, branch `feat/g173-slicer-items-a11y`
  ([desktop.md](desktop.md#interactions), "A slicer's items from the keyboard and in the
  accessibility tree"). The renderer records what it drew of each slicer item on its hit
  (`bicraft_render::hits::Check`: label, state, radio or not, place among the items, items per
  scroll step), and `crates/ui/src/slicer_items.rs` lays each item of a list, new list, tile or
  button slicer ("Select all" and a hierarchy slicer's rows included) as a check box, or a radio
  button for single select, named after its value with its checked state (mixed for a partly
  selected "Select all") and its place in the set, inside a group (radio group) named after the
  slicer under the slicer's figure. Ctrl+Right on the focused slicer enters its items
  (`point_keys`); the arrows (tiles in reading order), Home and End move egui's focus between
  them, only the focused one in Tab order, with a ring in the theme's `focus` token; an item past
  the ones shown scrolls the slicer (`visual_scroll::reveal`); Space or Enter selects as a click
  does, Ctrl+Space adds as Ctrl+click does; the status bar, the polite live region, says the
  item's new state; Escape gives the focus back to the slicer. A dropdown slicer's list is a
  group (radio group) named after the slicer, Ctrl+Right opens it with its first item focused and
  Escape closes it back to the slicer. Tests: `crates/ui/src/tests/slicer_items_ui_tests.rs`.
- **Left.** A classic slicer's horizontal tiles past the visual's width are not drawn, so not
  reachable (G165); the HTML viewer's slicer items (G175).
- **Effort.** M.

## P3

### G23. Windows overhead

- **What.** On the same machine, Windows is much slower than WSL for process start and small-file
  I/O:

  | Case | Windows | WSL |
  |---|---|---|
  | Process start | 23–29 ms | 2–3 ms |
  | `pbir::write_dir`, 100 pages (2,105 files) | 525 ms | 78 ms |
  | `tmdl::write_folder`, 1,000 tables | 589 ms | 95 ms |

  The likely causes are NTFS and on-access scanning, not our code. On Windows, a `bicraft run`
  batch or an MCP session amortizes the start cost: 100 separate processes take about 2× as long
  as one batch.
- **Why it matters.** Short CLI calls feel slower on Windows, the main target platform.
- **Status.** Done on 2026-10-14 ([benchmarks](benchmarks-log.md) hot spot 4). Process start is
  Windows' floor: a Rust hello-world starts as slowly as `bicraft --version`, so batching (`run`,
  MCP) stays the remedy. Small-file I/O now overlaps the opens on up to 16 threads and avoids
  extra opens (`metadata` before `read`, `canonicalize` per file): reading the 100-page report
  went from ~620 to ~155 ms, writing it from ~2.8 to ~1.4 s, rewriting an unchanged 1,000-table
  TMDL folder from ~500 to ~160 ms. Creating thousands of new files is still slow on Windows.
- **Where.** `crates/pbir/src/fs.rs`, `crates/tmdl/src/folder.rs`, `crates/tmdl/src/par.rs`.
- **Effort.** S.
- **Depends on.** Nothing.

### G24. TMDL edge cases

- **What.** From `tmdl.md` §"Known gaps":
  - Names with line breaks cannot be written.
  - Control characters are written, but Desktop rejects them.
  - Unknown nested objects become property blocks, which Desktop rejects.
  - TMSL string arrays in `extra` round-trip as a single string.
  - The indent width is inferred wrongly in one rare layout.
- **Status.** Fixed on 2026-10-14. The TOM oracle (development oracles, outside this repository) diffs BIcraft's TMDL with the TOM
  serializer of Desktop 2.158 both ways (`docs/formats/tmdl.md` §"TOM oracle"): BIcraft now
  rewrites TOM's TMDL byte for byte, reads it into the TMSL TOM's reader gives, and TOM reads
  everything BIcraft writes. The diff found and fixed about twenty more cases (data sources,
  role members, ordinals, dates, implied partitions and column types, quoting, property orders,
  the object kinds of TOM 17). Names with control characters or line breaks are refused by
  `write_folder` (`Error::UnwritableName`); the other three items are TOM's own behavior.
- **Where.** `crates/tmdl`.
- **Effort.** S.
- **Depends on.** Nothing.

### G25. SQLite features that are not supported

- **Checked on 2026-10-14.** A differential campaign against SQLite 3.49.1 (101 generated
  databases: page sizes 512 to 65536, UTF-8 / UTF-16le / UTF-16be, freelists with trunk pages,
  auto-vacuum full and incremental, checkpointed WAL files, payloads at every overflow
  threshold) found no reader or writer bug: every row matched SQLite and every identity
  `rewrite` passed `integrity_check` (`sqlite.md`, "Tests"). Two fixtures keep the cases the
  committed set lacked (`freelist_512_utf16be`, `wal_8192_incremental`). Frames still in a
  `-wal` side file are not read (the reader takes one file image), by design.
- **What remains.** From `sqlite.md`:
  - `WITHOUT ROWID` and virtual tables
  - VIRTUAL generated columns and non-literal defaults (read as Null)
  - expression and partial indexes
  - collations other than BINARY, NOCASE and RTRIM
  - files of 1 GiB or more
  - `rewrite` drops the freelist

  None of these occur in `metadata.sqlitedb`.
- **Where.** `crates/sqlite`.
- **Effort.** S–M.
- **Depends on.** Nothing.

### G26. PBIX package questions — fixed

- **Status.** Settled on 2026-10-14 against Desktop 2.158 and .NET's public
  `System.IO.Packaging` API (`pbix-package.md` §11):
  - `[Content_Types].xml`: Desktop's exact shape (BIcraft writes it); a part no entry covers is
    silently hidden, duplicates and schema violations make the file unreadable. `check_package`
    reports all of these.
  - Zip64, data descriptors and any entry order are accepted (forced Zip64 on a small PBIX
    opens). `bicraft-opc` has its own writer laid out like Desktop's files, with Zip64 where a
    value needs it (`WriteOptions::force_zip64` for tests); reading handles Zip64 and data
    descriptors under the size caps.
  - UTF-16 BOM: fatal before `Version` and `Settings`, tolerated before `DataModelSchema`.
  - `.zip` and `.tmp` open, like `.pbix` and `.pbit`.
  - Custom visuals: `CustomVisuals/<guid>/package.json` + `resources/<guid>.pbiviz.json`, item
    paths relative to `resources/` (checked with a visual of our own). They are read into the
    report in both forms, kept byte-identical on save, validated, and listed by the new
    `report.custom_visuals` command.
  - `/DataMashup`: absent from the 2.158-saved samples (V3 models).
  - Copilot containers (`pbix-package.md` §2, "Copilot containers"): `Copilot/` holds
    `version.json`, `settings.json`, `schema.json`, `examplePrompts.json`,
    `Instructions/{version.json,instructions.md}` and `VerifiedAnswers/` (`definitions/*.json`,
    `ResourcePackages/`); schemas and limits from Microsoft's public Copilot JSON schemas. Desktop checks:
    package text is UTF-16LE (UTF-8 refused), the container is parsed whatever `/Version` says,
    the 15,000-character instructions limit is enforced, root `VerifiedAnswers/` next to `Copilot/` is refused, and a project's
    `SemanticModel/Copilot/` is read only with `definition.pbism` 6.0 (ignored with 4.2). BIcraft
    keeps the parts on save, carries them PBIX ⇄ PBIP / PBIT (UTF-16LE ⇄ UTF-8, `/Version` 1.36,
    `definition.pbism` 6.0; a converted PBIX opened in Desktop) and `file.inspect` reports
    `details.copilot` (counts only).
  - Packages over 4 GiB (§11, "Packages over 4 GiB"): parts over 4 GiB stay in the file
    (`Part::deferred`) and are copied raw on save (streamed to a temporary file, then
    re-pointed); the model of such a `DataModel` is read by streaming XPress9 and keeping only the
    ABF header, directory, BackupLog and `metadata.sqlitedb`. Tested with sparse 5 GiB archives
    and backups (no 4 GiB in memory or on disk). Model edits into such a file are refused with a
    clear error; report edits work.
- **What remains.**
  - what Desktop's engine writes for a `DataModel` over 4 GiB (not producible on this machine)
  - model edits and conversions of a `DataModel` over 4 GiB (would need a streamed ABF rewrite)
  - a Desktop-written verified answer definition (its JSON shape)
- **Where.** `crates/opc` (`deferred.rs`, `zipwrite.rs`), `crates/xpress9/src/stream.rs`,
  `crates/abf` (streamed index), `crates/pbix` (`large.rs`, `copilot_files`), `crates/pbip`
  (`read_copilot_files` / `write_copilot_files`), `crates/pbixwriter`, `crates/engine`
  (`copilot.rs`, `save.rs`, `custom_visuals.rs`).
- **Effort.** S each.
- **Depends on.** Nothing.

### G27. In-flight UX milestones — done

- **Status.**
  - M2.4 is done (2026-10-13): `report.apply`, `report.check` and `report.extract`, with stable
    ids, shelf and grid layout and visual property commands (`docs/dev/mcp.md` §"Declarative
    reports").
  - M8.1 is done (2026-10-13): the live viewer (`bicraft view PATH`, `bicraft mcp --view`).
  - M8.2 is done (2026-10-14): the common visuals are rendered with the report theme and with
    data from VertiPaq or BIcraft's DAX evaluator; filters, slicer selections, text boxes,
    subtitles, dividers and images show.
- **What is left.** Minor: text-box runs bound to a measure, titles set by a measure, deeper
  levels of hierarchy slicers.
- **Where.** `crates/engine` (snapshot, preview evaluator), `crates/view`.
- **Effort.** S for what is left.
- **Depends on.** Nothing.

### G28. Stale or missing documentation — fixed

- **Status.** Fixed on 2026-10-14. Each item below was checked against the code:
  - `dax-oracle.md` "Results" now gives the 1142-entry run and the 99% floor (updated with G4).
  - `abf.md` documents add and remove.
  - `metadata-sqlitedb.md` and `pbix-package.md` record that Desktop opens metadata-only saves
    (M5.1), and `pbix-package.md` §8 no longer says `file.save_as` writes a package only from
    the same kind of file.
  - `docs/dev/mcp.md` describes PBIX/PBIT saves with structural and report edits, and conversions.
  - `docs/formats/data-sources.md` exists.
  - The VertiPaq "Encoder" (`vertipaq.md` §11) and metadata "Structural writing" sections exist.
  - `ROADMAP.md` M1.5 records the TMDL check; the M3 and M5 texts reflect G1, G2 and G3; the
    `docs/gaps.md` row is ✅.
  - `README.md`: status table, known limits, quick start (`convert`, `view`) and MCP tool list.
  - `CONTRIBUTING.md`: `cargo xtask bench` and the fuzzing layers.
- **What (original).**
  - `dax-oracle.md` "Results" (91.8%, 90% floor) predates the 97.6% figure and 96% floor in
    `ROADMAP.md` and `crates/dax/tests/oracle.rs`.
  - `abf.md` says there is no add or remove, but the ABF writer now has both.
  - `metadata-sqlitedb.md` and `pbix-package.md` still list Desktop acceptance of metadata-only
    saves as open. M5.1 settled it.
  - `docs/dev/mcp.md` describes PBIX/PBIT save as unavailable.
  - `crates/data` points to a missing `docs/formats/data-sources.md`.
  - The VertiPaq "Encoder" and metadata "Structural writing" sections are referenced but missing.
  - `ROADMAP.md` M1.5 text still says the TMDL writer is in progress.
- **Effort.** S.
- **Depends on.** Nothing.

### G35. Every command has its button (M11) — fixed

- **Status.** On 2026-11-05 (branch `feat/m11-ribbon`): the app's ribbon is the engine's command
  registry (`crates/ui/src/ribbon.rs` over `registry_table.rs`, a generated copy of
  `bicraft_engine::COMMANDS` the browser compiles too): File (the Backstage, which lists the
  File tab's commands), Home, Report, Model, Data, Analyze, View and the contextual Visual, Table
  and Measure tabs; every ribbon-placed command is a button of its group with its EN/FR label,
  icon and tooltip, greyed with the session's reason (the snapshot's `commands.disabled`, the
  reader role on top). Menu-placed commands are in the right-click menus of a visual, a page tab
  and the model diagram's objects; the registry's shortcuts work. On 2026-11-05 (branch
  `feat/m11-palette`, M11.2): the command palette (Ctrl+Shift+P) lists every command of the same
  registry with the same enabled state, and `form::open(app, id, prefill)` builds any command's
  parameters form (the ribbon, the menus and the palette use it). `every_command_has_a_button`
  (M11.3) reads the palette's own entries and fails on a command no table reaches or a button
  without a command. On 2026-11-05 (branch `feat/ui-forms-polish`): answers are grids (sortable
  columns, Copy as TSV, only the visible rows laid out) and key/value trees with a JSON toggle
  (`crates/ui/src/answer.rs`), in the form and the answer window; every object kind has a picker
  (the snapshot lists hierarchies, partitions, calculation items, shared queries, roles,
  cultures and report measures by name; environment profiles come from the new read command
  `env.list` through the document's source), and the model diagram's menus list the objects
  their commands act on; optional values show the command's default (`Param::default` in the
  engine, on every optional boolean with a fixed one); the title row has the search button; in
  the browser F5 is kept from the browser and New is Alt+N (browsers keep Ctrl+N), shown there
  only.
- **Left.** On `bicraft view` in the browser (no command endpoint) the profile picker stays free
  text, as every command there.
- **Effort.** —

### G36. Browser document tabs as parallel views — done

- **Status.** On 2026-11-05 (branch `feat/webui-parallel-views`): the browser's document tabs no
  longer take turns in the workspace's one session. Each workspace file's tab is a **document
  view** on the server (`POST …/view/api/session {"file"}`, [mcp.md](mcp.md), "Document views"):
  a private session of its own on that file, with its own snapshot, event stream, interactions
  and MCP endpoint (`/w/<id>/mcp/view/<view>`), so tabs are edited side by side as on the
  desktop. Saves follow the editor rules (`expected_revision` per view) plus a per-file check
  (`file_conflict`: a save over a revision the session never read writes nothing), the
  workspace's own session included. Caps per user (8) and per workspace (32), the memory check,
  idle expiry (30 min, four times as long with unsaved edits) and readers' read-only views; a
  refusal closes the tab with the server's message in the tab strip. Existing MCP clients of
  `/w/<id>/mcp` are unchanged.
- **Deployment.** On 2026-11-05 (branch `chore/deploy-followups`): the `bicraft` chart's
  `viewer.documentViews.perUser` / `.perWorkspace` / `.idleSeconds` and the controller's
  `workspaces.pod.maxViewsPerUser` / `maxViews` / `viewIdleSeconds` set the three flags (0 keeps
  the server's defaults); `/metrics` has `bicraft_document_views_open{mode}`,
  `bicraft_document_views_max` and, with the workspace label,
  `bicraft_workspace_document_views_open` ([kubernetes.md](kubernetes.md), "Observability").
- **Page close.** On 2026-11-26 (branch `fix/g36-tab-close`): a page that goes (its browser tab
  or window closed, a reload, another page) closes the views its tabs hold on `pagehide`, as
  `keepalive` requests (`POST …/api/close?v=` with each view's token), so the server drops them
  at once instead of after `--view-idle`; their unsaved edits stay in the recovery journal
  (`--recovery-dir`, G40) and are offered when the file is opened again. The idle expiry stays
  the fallback: a page kept in the back-forward cache keeps its views (it may come back), and a
  release the browser never sends (a crash, a lost network) waits for it.
- **Upload merge.** On 2026-11-28 (branch `feat/g36-upload-merge`,
  [recovery.md](../dev/recovery.md), "Rebasing onto a new file"): an upload (`PUT` or a zipped project)
  over a file a document view or the workspace's session holds unsaved edits to merges instead of
  answering 409: the upload becomes the session's base, and its edits replay on top from its
  recovery journal as `recovery.apply` replays them, stopping at the first that fails. The
  answer's `merged` says, per session, how many applied, which failed and why, and which did not
  apply; when the replay stopped, the old journal is kept with a recovery copy of the edited model,
  offered in the tab's recovery prompt, so nothing is lost silently. 409 stays when the edits
  cannot be merged (no `--recovery-dir`, a journal holding a recovery copy, a model never saved),
  with `X-Bicraft-Merge: F`, and for a deletion. Tests (`crates/mcp/tests/http_docviews.rs`):
  `an_upload_merges_into_a_view_with_unsaved_edits`,
  `a_merge_that_fails_part_way_keeps_the_rest_for_recovery`.

### G37. Calendar math through a date crate (M11.9, `jiff` since M11.43) — done

- **Status.** On 2026-11-05 (branch `feat/m11-chrono`): every civil-date conversion, leap year,
  month length, month shift, month end, weekday and ISO week of DAX (`crates/engine`), M
  (`crates/data`), `bicraft-locale`'s .NET and VB patterns, the PBIX, metadata and Databricks
  readers and writers, the renderer's date axes and the engine's timestamps goes through
  `bicraft_locale::calendar`, built on `chrono` (docs/formats/dax-functions.md, "Calendar").
  On 2026-11-23 (M11.43) the module moved from `chrono` (RUSTSEC-2026-0543, unmaintained) to
  `jiff`, with the same answers (the golden test unchanged).
  `crates/engine/tests/calendar_golden.rs` holds the port to the answers recorded from the
  hand-written code before the move (4 134 lines, all unchanged).
- **Left.** Nothing. On 2026-11-25 (branch `chore/g37-calendar-code`) the last copies went: the
  RFC 3339 timestamps of `crates/controller/src/spec.rs`, of the MCP HTTP request log
  (`crates/mcp/src/http/reqlog.rs`) and file listing (`crates/mcp/src/http/files.rs`), the
  Backstage dates (`crates/ui/src/backstage.rs`) and the `engine-bench` data generator's calendar
  (`xtask/src/engine_bench.rs`) call `bicraft_locale::calendar`, each held to its old strings by
  tests run on the old code first (year ends, 2000-02-29, 2024-02-29, 2100-02-28 and 2100-03-01).
- **Effort.** —

### G59. Enter data as an editable grid (2026-11-18) — done

- **Done (2026-11-18).** Home › Enter data opens a typed grid (add, rename, remove columns and
  rows, a type per column, TSV paste, first row as headers) that writes Desktop's Enter data
  query (`Binary.Decompress` and `Table.TransformColumnTypes`, values in the model's query
  culture) through `table.enter_data`, one undo step; Edit data (Data pane and diagram table
  menu, tables with `entered_data: true`) reads it back with `table.entered_data` and replaces it.
- **Checked in Desktop (2026-11-23, Power BI Desktop 2.159.1231.0, Store edition).** A project
  whose Enter data table BIcraft wrote (a text column with a `""` cell and a `null` cell) opens,
  refreshes and loads the table; both cells show blank, as two separate rows in a table visual.
- **Edit data in Desktop (2026-11-23, same version).** On rows holding `null`, Desktop's Edit
  (the Create Table dialog of the Source step) failed and did not open; Desktop's own payload
  writes every empty cell as `""`. BIcraft now writes `""` for every empty cell (a null text
  cell becomes an empty text; typed columns read `""` as null in the type step, as before):
  regression test `entered_rows_hold_empty_texts_not_nulls_as_desktop_writes_them`. A table
  written that way opens in the dialog with all its rows and columns; one cell edited (20 to 21)
  and saved, the TMDL differs only by the new payload, whose rows differ only in that cell, and
  an added `annotation PBI_NavigationStepName = Navigation`.
- **Ctrl+V (2026-11-26, branch `feat/g59-paste`).** Both shells turn Ctrl+V into one egui
  `Paste` event holding the clipboard's text with `\r\n` made `\n` (egui-winit 0.36.2 on the
  desktop, eframe 0.36.2's page `paste` listener in the browser), so the grid reads that event
  in both. Cells (a tab or a line break) fill the grid from the selected cell, growing its rows
  and columns; any paste while no text box has the focus does too. A single value goes into the
  focused text box without the line break a spreadsheet's copy of one cell ends with (it used to
  leave a trailing space). While the grid is open the Report canvas no longer reads the paste
  (it showed "The clipboard holds no BIcraft visuals."). Kittest
  `ctrl_v_fills_the_grid_from_the_selected_cell_and_grows_it`, seen failing on both points first.
- **Left.** Nothing. The automated tests feed the shells' `Paste` event; a Ctrl+V from the OS
  clipboard in the running app is a manual check.
- **Effort.** —

### G8. Distribution: first release v0.1.0 — done

- **Status.** `bicraft-cli setup` is done (M7.2): it registers the MCP server with Claude Code,
  Claude Desktop, VS Code, Cursor and Codex, with a dry run, backups, uninstall and
  `setup doctor` (`docs/dev/mcp.md` §"Setup"). On 2026-11-27 the binaries were renamed as in
  DeckCraft (the desktop app `bicraft`, the CLI `bicraft-cli`); both archives of `cargo xtask dist`
  carry both programs, the Linux archive is a glibc build with the app's desktop integration, and
  `release.yml` runs `cargo xtask dist` per OS ([releasing.md](../dev/releasing.md)).
- **Done 2026-11-28.** The public repository github.com/digorpeptra/BIcraft runs the CI workflow
  on its pull requests (Windows, Ubuntu, MSRV, lint, deny, wasm32: all green on the v0.1.0 pull
  request). The tag `v0.1.0` ran `release.yml`, which built both archives; the release is
  published with `SHA256SUMS`. The downloaded archives were checked: the checksums match,
  `bicraft-cli --version` names the tag's commit, and the Linux binaries need glibc 2.35.
- **Left.** Nothing for this gap. The binaries are not code-signed, and the Linux desktop app has
  not been run in a full desktop session ([releasing.md](../dev/releasing.md)).
- **Effort.** —

### G38. Dependencies and repository hygiene left after M11.5 — done 2026-11-30

- **Status.** M11.5 landed `SECURITY.md`, the PR template, Dependabot, `deny.toml` with its CI
  job and `cargo xtask deny`, `cargo xtask assets` in the gate and SHA-pinned actions
  ([ci.md](ci.md) "Assets and dependencies").
- **Left.**
  - Done 2026-11-05 (`deps/zip-9`): `zip` 9.4 (feature `deflate-flate2` only; zopfli and
    `arbitrary` leave the tree) replaces 2.4, so RUSTSEC-2026-0367, -0368, -0369 and -0429 no
    longer apply; `crates/opc/src/extract.rs` still extracts entry by entry and now also refuses
    what `zip` reports as a symlink. The renderer reads fonts with `skrifa` and shapes with
    `harfrust` (the versions epaint uses) instead of `ttf-parser` and `rustybuzz`, which leave
    the tree (RUSTSEC-2026-0206, -0192); the UI's font tests read cmaps with skrifa. `deny.toml`
    ignores no advisory. Checked: the 34 PBIX/PBIT fixtures of `BICRAFT_TESTDATA` give the same
    bytes before and after when opened and written (as they are and through `write_model`); the
    `cargo xtask dist` zip is identical (zip 9 needs `System::Unix` for its Unix modes);
    `crates/opc/tests/golden_bytes.rs` pins the writer's bytes (CRC and length taken under zip 2)
    and reads them back from memory, from a file on several threads and deferred; the render
    goldens and 4 967 text measures over bundled and system faces are bit-identical.
  - Done 2026-11-26 (`chore/g38-hygiene`): `colored` (MPL-2.0) leaves the tree with `dify`,
    `open` and the rest of `egui_kittest`'s `snapshot` feature, which the desktop's `gpu-tests`
    no longer enable: the screenshot tests only call `Harness::render` (the `wgpu` feature) and
    save PNGs with tiny-skia. `deny.toml` drops its MPL-2.0 exception; no crate needs it.
  - Done 2026-11-26: GitHub issue forms under `.github/ISSUE_TEMPLATE/` (bug report, feature
    request; blank issues off), with security reports sent to the private advisory of
    [SECURITY.md](../../SECURITY.md) and a no-client-data checkbox.
  - Done 2026-11-30 (`chore/g38-publish`): every workspace crate is `publish = false`
    (`[workspace.package]`, `publish.workspace = true`), and `deny.toml` refuses wildcards with
    `allow-wildcard-paths = true`, so only the workspace's own path dependencies pass (seen red
    without that line).
  - Done 2026-11-26 (`fix/g38-queued-gauge`): `bicraft_tool_calls_queued` counts a tool call
    only while it waits at its workspace's session gate (`crates/mcp/src/http/rwgate.rs`), raised
    and lowered under the gate's mutex after a write has announced itself; a call that gets the
    lock at once is not counted ([kubernetes.md](kubernetes.md) metrics table). The HTTP test
    `a_write_waits_for_reads_and_later_reads_see_it` runs once, without retried rounds.
- **Effort.** S each.

### G40. Auto-recovery and autosave — done

- **Status.** On 2026-11-05 (branch `feat/auto-recovery`, [recovery.md](../dev/recovery.md)): every
  edit since the last save is journaled (one JSON line per command, its GUIDs recorded so a replay
  is exact; a full recovery copy for commands with outside inputs, an undo past the save and past
  the 4 MiB cap) in the per-user recovery folder (desktop) or the server's `--recovery-dir`.
  Opening the file again offers the edits (the prompt, File > Home, `recovery.list`),
  `recovery.apply` replays them through the normal commands and stops at the first failure; a
  file changed since is recoverable from a recovery copy only. An expired browser view, a dropped
  session and a server restart lose nothing. Autosave (opt-in) saves PBIP projects every N minutes
  or after N seconds without an edit, through `file.save` and its checks; PBIX and PBIT are not
  offered (repacking cost).
- **Never-saved models, view settings, every tab.** On 2026-11-26 (branch `feat/g40-recovery`,
  [recovery.md](../dev/recovery.md)): a model never saved (`model.new`, an import read into a new model)
  is journaled under a key of its own, its first edit as a recovery copy; `recovery.list {all}`
  and the start screen list it (`base: "untitled"`, the model's name), and `recovery.apply {id}`
  recovers it in any session without unsaved edits (File > Home: "New model, never saved",
  Recover in the open tab). `project.new` and `file.save_as` end its journal. The view settings
  (visual text language, captions' culture, as-of date, the reader's page) are journaled (header
  and `view` lines) and put back after the edits (`view: {applied, errors}`). Autosave runs for
  every open document tab, each on its own clock.
- **New tab.** On 2026-11-28 (branch `feat/g36-upload-merge`): on the desktop, File > Home's
  Recover of a never-saved model opens it in a new tab of its own (`Origin::Recovered`: a new,
  empty session runs `recovery.apply {id}`; no file until Save As), with no document open too,
  instead of replacing the open tab's content. The browser still recovers it into the open tab
  (its tabs are server document views on workspace files). Test:
  `a_never_saved_model_is_recovered_into_a_new_tab` (`apps/bicraft-desktop`).
- **Data sources, instances, closed.** On 2026-11-30 (branch `feat/g40-recovery-copies`,
  [recovery.md](../dev/recovery.md)): the journal keeps where the session reads its tables' data from
  (`data_root`, a PBIP project's explicit `cache_abf`: header `data`, and a `data` line when
  `file.set_cache_abf` changes it), and `recovery.apply` puts them back where the session has
  none of its own (`data: {restored, kept, errors}`). Imported rows are in the model already (a
  `#table` partition, in the recovery copy); a model's stored data is the reopened file's own. A
  folder or file that is gone cannot come back: the offer says so (`data_missing`, a note in the
  prompt) and the answer names it. A session writes a holder file next to its journal
  (`<journal>.owner.json`: process id, instance start, file, user), so `recovery.list` answers
  `held` (the journals running sessions hold, with their instance; alive while the journal is
  locked) and the desktop's start screen lists them after the offers ("Open in another running
  BIcraft (process N, started DATE)" or "another tab of this window"). Zoom and panes stay out of
  the journal, by decision: the status bar's zoom is one setting of the window for every tab over
  the page's journaled View › Page view, the panes are UI preferences saved with the window's
  settings (back after a crash anyway), the diagram's zoom and pan a tab's passing view. Tests:
  `a_recovered_session_gets_its_data_sources_back`,
  `the_listing_names_the_instance_holding_a_journal` (engine),
  `the_start_screen_names_the_instance_holding_a_journal` (`apps/bicraft-desktop`).
- **Deployment.** On 2026-11-05 (branch `chore/deploy-followups`): the `bicraft` chart sets
  `--recovery-dir /var/lib/bicraft/recovery` on a claim of its own (`recovery.*`, on by default,
  1 GiB, kept on uninstall, refused inside the workspace root) and `recovery.allowAutosave`; the
  controller gives each workspace a claim `bws-<id>-recovery` with the data claim's reclaim
  policy (`workspaces.recovery.*`, `status.recoveryClaim`), so an idle scale to zero keeps
  unsaved edits; `/metrics` has `bicraft_recovery_journals` and `bicraft_recovery_journal_bytes`
  ([recovery.md](../dev/recovery.md), "In Kubernetes").

### G57. "Show items with no data" (2026-11-18) — done 2026-12-01

- **Done (M11, 2026-11-18).** `visual.show_items_no_data` sets the role's `showAll`; the preview
  lists the rows of the category's table that pass the filters, with empty values.
  `visual.show_value_as` writes a percentage of the grand, column or row total as the
  projection's `Arithmetic`/`ScopedEval` (public `semanticQuery` schema); the preview divides by
  the visual evaluated at that scope. Both are in the Build pane's well item menu.
- **Checked in Desktop (2026-11-23, 2.159.1231.0 Store).** A PBIP BIcraft wrote opens: the
  matrix's percent of column total and the chart's percent of grand total show the right
  percentages and Desktop names them as its own quick calculations; a table's `showAll` lists
  the category with no data. A chart with both `showAll` and a percent of the grand total is
  drawn without the empty categories and flagged (the two are not compatible in Desktop): the
  preview now leaves them out too and `visual.show_items_no_data` / `visual.show_value_as` warn
  ([formats/pbir.md](../formats/pbir.md) "Show items with no data").
- **Left (until 2026-12-01).** The two PBIR forms were not compared with a file Desktop saved itself (operand order,
  the scope Desktop writes for a column total, its `queryRef`, the `0.00%` format); `showAll`
  beside a percent of a column or row total not tried in Desktop; the subtotal levels' empty
  members and the hierarchy levels in the Scope (below) not opened in Desktop. Other Show value
  as kinds of Desktop's menu, if any, are not modelled.
- **Done (2026-11-27, branch `feat/g57-subtotals`).** A matrix's subtotal levels list the members
  with no data of their show-all fields (`preview_matrix::levels`), so a collapsed matrix shows
  an empty category as its leaf rows do. A percent of a column or row total over hierarchy-level
  rows or columns is accepted and writes every level of the role in the `ScopedEval` Scope as
  its projection's `HierarchyLevel` expression (the schema says the scope holds columns; a level
  groups by its column; inferred), read back as the same percentage from PBIP and PBIX (legacy
  `prototypeQuery`). Per-level subtotals (`subTotals` `perRowLevel` / `perColumnLevel` with
  `selector.metadata`) were already read, drawn and written (formats/pbir.md "Matrix expansion
  and per-level subtotals"). Tests: engine `a_matrix_subtotal_level_lists_its_items_with_no_data`
  and `a_percentage_over_hierarchy_level_rows_writes_the_levels_in_its_scope`, each seen red
  without its change.
- **Compared with a file Desktop saved (2026-12-01, 2.160.1151.0 Store, French UI).** On a PBIP
  BIcraft wrote, Desktop's field well menus set Percent of column total and of row total on two
  matrices, Percent of grand total on a column chart (its menu offers only that and No
  calculation) and Show items with no data on the matrices' Rows and Columns and a table's Values;
  the PBIP Desktop saved was read back. Desktop writes the column and row totals' scope as the
  role, `[{"RoleRef": {"Role": "Columns"}}]` / `Rows`, not the role's columns, and keeps the
  field's own `queryRef`; `showAll` and the `Arithmetic` operand order were BIcraft's. Fixed:
  BIcraft writes the `RoleRef` scope (so a hierarchy level is in scope through its role) and the
  field's `queryRef`, and reads both forms (its earlier form too); its queries then equal
  Desktop's but for Desktop's `"active": true` on column projections, a default
  `sortDefinition` and the UI-language prefix of `nativeQueryRef`. Desktop drew BIcraft's new file
  with its own percentages; a matrix with `showAll` and a column or row total lists the empty
  members blank, with no warning. Desktop saved no format string for the percentages (it shows
  them as `0.00%`). A collapsed two-level matrix (Rows Category, Region; `showAll` on Rows) lists the empty
  category at the top level with a blank subtotal, as BIcraft's preview does. Test: report `show_value_as_is_a_scoped_division` (seen red
  first), engine `both_options_survive_a_pbip_save_and_reopen` and
  `a_percentage_over_hierarchy_level_rows_scopes_the_rows_role`. Not modelled: Desktop 2.160's
  new *Customize total calculation* item of the value menu (outside this gap). Note:
  [formats/pbir.md](../formats/pbir.md) "Show value as".
- **Effort.** S.

### G131. Q&A setup and linguistic schema (2026-12-02, closed 2026-12-05)

- **Status.** Closed 2026-12-05, not pursued by the maintainers' decision: Q&A is retired from
  Desktop and the Service (Microsoft's announcement, December 2025), so new Q&A commands would
  serve a feature on its way out. Before that it was P3 because Desktop 2.160 shows that Q&A retires in February 2027. Synonyms are
  written (`model.set_properties`, the model culture's Q&A schema).
- **Left.** The Q&A language (English, Spanish preview) and the linguistic schema's view, import
  and export as commands; Q&A setup's teach and suggest pages. Answering questions is not a
  goal.
- **Effort.** S.
- **Kept.** A culture's linguistic schema is still read and written unchanged with the model
  (TMDL, TMSL and PBIX), and synonyms stay editable.

### G134. Fuzz coverage of the M evaluator and two connectors (2026-12-02, closed 2026-12-02)

- **Status.** Closed 2026-12-02. Opened while writing [threat-model.md](threat-model.md). Hardening, no known
  crash.
- **What (original).** A cargo-fuzz target and a stable smoke test for M text through parsing and
  evaluation together (with the default `bicraft_data::Limits`, no connector, no `data_root`); the
  `import_readers` target reaches M documents only as part of a file. Fuzz targets for the
  Snowflake SQL API and Databricks statement API answers (JSON, chunk links, Arrow or JSON
  rows), which today have only their protocol tests (`crates/snowflake/tests/sql_api.rs`,
  `crates/databricks/tests/statement_api.rs`).
- **Effort.** S to M.
- **Done (2026-12-02).** Three cargo-fuzz targets with their stable smoke tests
  ([fuzzing.md](fuzzing.md) "Targets"): `m_evaluate` (`crates/data/tests/fuzz_smoke.rs`: M text
  through `m::load_m` as a query and as a table cell, no file access, no connector; the default
  `Limits` with a smaller work and time cap in the smoke test, a 5 s wall-clock cap in the fuzz
  target), `snowflake_answers` and `databricks_answers` (`crates/snowflake/tests/fuzz_smoke.rs`,
  `crates/databricks/tests/fuzz_smoke.rs`). The connectors' answer reading was pulled out of
  their HTTP clients into pure functions that the queries and the new `read_answer` entry points
  share (no change of behaviour). Neither connector reads Arrow (Snowflake asks for `jsonv2`,
  Databricks for `JSON_ARRAY`), so JSON rows are all there is to fuzz. Finding F6 fixed (Snowflake
  timestamps outside 1677–2262 were refused). The cargo-fuzz campaigns themselves were not run:
  the WSL distro has no nightly toolchain or cargo-fuzz.

### G135. Large files refused by the Navigator, editor and Parquet (2026-12-02, closed 2026-12-03)

- **Status.** Closed 2026-12-03. Was P1 (large volumes come first; raised from P2 at merge, 2026-12-02). Found by `cargo xtask bench recent` at 10 M rows
  ([benchmarks-log.md](benchmarks-log.md#recent-features-2026-12-02)). A refresh streams a CSV file of
  any size up to 64 GB (the fast path), but the other readers keep the M evaluator's limits: a
  file of at most 256 MB through `File.Contents`, at most 10,000,000 rows a table.
- **Left.**
  - `source.navigate` and `query.profile` refuse the 348 MB `Ventes.csv` (10 M rows): "file is
    larger than 268435456 bytes".
  - The Power Query editor's preview of that file refuses even its first step ("more than
    10000000 rows"): the preview reads the whole file although it shows 1,000 rows.
  - `table.import` of a 288 MB Parquet file (10 M rows) is refused: `Parquet.Document` reads
    the whole file into memory through `File.Contents`. Parquet files of several hundred MB are
    common.
  - Wanted: previews and profiles that stream their rows (the profile's top rows, the full
    profile counted column by column), and a Parquet reader that maps or streams the file by
    row group, under the memory limit (`BICRAFT_MEMORY_LIMIT`) instead of a fixed byte cap.
- **Effort.** M.
- **Done (2026-12-03).** `File.Contents` gives a binary read when its bytes are used (the byte cap
  applies then). `Csv.Document` under `Table.FirstN` reads only the start of such a file, in
  growing prefixes cut at a line feed ([formats/data-sources.md](../formats/data-sources.md),
  *First rows only*); the Navigator sniffs the first 64 KiB. `Parquet.Document` reads a file range
  by range through `bicraft_parquet::Reader` (footer, then column chunk by column chunk; under
  `Table.FirstN`, the first row groups only), capped by the rows, cells and texts it keeps, not
  the file's size; a fast path loads `Parquet.Document` (with or without one type step) without
  an M row per record, row group by row group into the refresh's sink
  ([formats/parquet.md](../formats/parquet.md), *Large files*). `query.profile {full: true}`
  counts each column as rows come (`bicraft_data::m::load_m_streamed_counting`): a CSV or Parquet
  query of the fast paths' shape streams and is never held, without the row cap; the fast CSV
  path now counts error values per column. Tests seen red first: `crates/data/src/m/tests_large.rs`
  (byte and row caps lowered so small generated files are over them). Indicative, on one machine
  shared with another agent, 10 M rows: `source.navigate` of the 348 MB CSV 3.7 ms, the editor's
  first step 4.1 ms and edited filter 36.7 ms, the full profile 4.97 s and 0.47 GB, a refresh from
  the 288 MB Parquet file 13.5 s and 1.28 GB ([benchmarks-log.md](benchmarks-log.md#after-g135-2026-12-03)).
  Left elsewhere: the preview of a step after a sort still reads every row and is refused on a
  CSV file over 256 MB (G140); Parquet load speed (G136).


### G137. Excel and JSON load speed (2026-12-02, closed 2026-12-03)

- **Status.** Closed 2026-12-03. A 1 M-row refresh took 6.99 s from `Ventes.xlsx`
  (load 6.44 s) and 5.13 s from `Ventes.json` (load 4.66 s, peak 1.04 GB), against 0.72 s from
  CSV (load 0.28 s) (measured, [benchmarks-log.md](benchmarks-log.md#recent-features-2026-12-02)).
- **Done (2026-12-03).** The Navigator's queries of a workbook item (`Excel.Workbook` →
  `Source{[Item=…, Kind=…]}[Data]` → optional `Table.PromoteHeaders` → optional
  `Table.TransformColumnTypes`) and of a JSON list of records (`Json.Document` →
  `Table.FromRecords` → optional `Table.TransformColumnTypes`) load without an M value per cell
  (`crates/data/src/m/fastexcel.rs`, `fastjson.rs`, sharing `fastload.rs` with the Parquet path;
  [formats/data-sources.md](../formats/data-sources.md) *Fast Excel and JSON loading*). The sheet
  is read by a tokenizer that allocates nothing per tag (`xml::Lexer`, now under the evaluator's
  `xml::Reader` and `Excel.Workbook` too), each cell converted straight into its column; the JSON
  document is read record by record. Any other shape, and the layouts and errors the evaluator
  reports, run in the evaluator. Differential tests compare the two paths, result and error
  counts, on generated inputs: `generated_workbooks_load_the_same_by_the_fast_path`,
  `generated_json_lists_load_the_same_by_the_fast_path`, plus one test per path that the
  Navigator's query takes it (all four seen red against stubs). Measured on 2026-12-03 (3 runs,
  indicative): Excel 6.99 s to 2.05 s (load 1.62 s), JSON 5.13 s to 0.98 s (load 0.62 s), peak
  0.66 to 0.41 GB and 1.04 to 0.38 GB ([benchmarks-log.md](benchmarks-log.md#after-g137-2026-12-03)).
- **Done (2026-12-03, second part).** A workbook file keeps its worksheet parts in the file
  (`bicraft_opc::Package::open_deferring_if`, `Part::stream`, checked against the entry's size and
  CRC-32 at its end): a sheet read to its end is inflated on one thread, cut into pieces of about
  1 MiB before a `<row` tag, each piece walked on its own thread, and the rows taken in document
  order (`crates/data/src/m/lib/source/par.rs`); a piece walked alone is used only when that is
  what one walk of the whole text gives there, else it is walked again from where the walk before
  it stopped. The rows reach a refresh's sink 65,536 at a time when every column has a type
  ([formats/data-sources.md](../formats/data-sources.md), *Workbook files read as streams*).
  Tests: `a_long_sheets_rows_reach_the_sink_in_chunks` (seen red: one chunk),
  `generated_workbooks_read_from_the_file_as_from_memory` (file against the same workbook in
  memory, whole items and first rows), `a_sheet_walked_in_pieces_gives_the_events_of_one_walk`
  and `a_text_read_in_pieces_gives_the_tokens_of_the_whole_text` (each seen red against a broken
  check). Measured on 2026-12-03 (5 runs, indicative, other agents on the machine):
  `refresh.excel` 1.32 s (load 0.87 s), peak 0.25 GB
  ([benchmarks-log.md](benchmarks-log.md#after-g137-and-g138-streams-2026-12-03)).
- **Not changed.** A workbook in memory (not a sandboxed file: `Binary.Combine`, a web source) is
  still read whole. Before the item, the workbook's other sheets are scanned whole for their used
  range (the errors `Excel.Workbook` raises on them), on several threads too.
- **Effort.** S.

### G138. Excel Navigator speed (2026-12-02, closed 2026-12-03)

- **Status.** Closed 2026-12-03. `source.navigate` of a workbook with one 1 M-row
  sheet took 15.2 s and 0.63 GB (measured, [benchmarks-log.md](benchmarks-log.md#recent-features-2026-12-02)),
  more than loading the sheet in a refresh (6.4 s): it evaluated `Excel.Workbook` in full three
  times (the listing, then the type detection's two reads of the first rows).
- **Done (2026-12-03).** The listing looks at the first two rows of each sheet only (enough to
  tell a header row; `Interp::peek_rows`), and the type detection's `Table.FirstN` reads a
  workbook item for its first rows (`eval/prefix.rs`, `Source{[Item=…]}[Data]` over
  `Excel.Workbook`): the rows past them are not made into values, only scanned without
  allocation for the sheet's used range, so the item keeps the columns and blank rows of a full
  read; an Excel table reads its header and first rows and stops. The rows given are those of the
  full read (differential test `a_workbook_items_first_rows_are_those_of_the_whole_read`; a row
  written out of order falls back to the full read). Test
  `listing_a_workbook_reads_the_first_rows_of_its_sheets_only` (seen red: a sheet over the row
  limit made the listing fail). Measured on 2026-12-03 (3 runs, indicative): 15.2 s to 2.86 s,
  peak 0.63 to 0.30 GB ([benchmarks-log.md](benchmarks-log.md#recent-features-2026-12-02), "After G142
  and G138").
- **Done (2026-12-03, second part).** Each of the Navigator's three evaluations opens the package
  without inflating its worksheets (G137); the listing and an Excel table's first rows inflate
  only the start of the sheet and stop. The first type-detection read scans the sheet once, on
  several threads, and what it finds (used range, cells holding a value, rows in order) is kept
  for the process, keyed by the part's CRC-32, sizes and shared-string count (64 entries at
  most): the second read stops after the first rows. Tests seen red first:
  `navigating_a_workbook_inflates_each_sheet_whole_once_at_most` (3 whole inflations before) and
  `listing_a_workbook_inflates_only_the_start_of_its_sheets` (1 before). Measured on 2026-12-03
  (indicative, other agents on the machine): `navigate.excel` 0.57 s cold (median of 4 fresh
  processes, 0.56–0.60 s), 5 ms with the used range kept, peak 0.03 GB
  ([benchmarks-log.md](benchmarks-log.md#after-g137-and-g138-streams-2026-12-03)).
- **Damaged files.** A worksheet whose text is not UTF-8 is still left out, by the reads that
  reach its bad bytes; a read that stops before them (the listing) shows it. A worksheet whose
  bytes do not match its CRC-32 fails when read to its end, not when the package is opened.
- **Effort.** S to M.

### G30. DAX evaluator coverage (closed 2026-12-03)

- **Status.** Closed 2026-12-03 (was P2). Mostly fixed on 2026-10-23 (branch `feat/dax-coverage`). See
  `docs/formats/dax-functions.md` §"Evaluator coverage" for the functions added, the behavior
  taken from the engine, what is still refused and the known differences; `docs/dev/dax-oracle.md`
  §"Function coverage" for the corpus (501 queries recorded on Desktop 2.159).
- **What.** Functions outside the evaluator are refused (`not supported`), so a measure using
  them could not be evaluated without Desktop (an evaluation harness would count them as "not evaluated").
  Calculation groups were not applied, dynamic format strings not evaluated, `UTCNOW()` was
  `NOW()`.
- **Lot 20 (2026-11-18).** `OFFSET`, `INDEX`, `WINDOW`, `RANK`, `ROWNUMBER` (`ORDERBY`,
  `PARTITIONBY`, `MATCHBY`, blanks, ties), `GROUPBY` with `CURRENTGROUP()`, `NATURALINNERJOIN`,
  `NATURALLEFTOUTERJOIN` and the month, quarter and year opening and closing balances are evaluated
  (`crates/engine/src/preview_eval_window.rs`); the 15 coverage-oracle entries for them agree, the
  other tests' values are documented, not oracle-checked; several choices are unconfirmed (several
  current rows, tie-breaking, blank joins, the opening balance's day:
  [formats/dax-functions.md](../formats/dax-functions.md) "Evaluator coverage"); a window over a
  large relation in every cell is O(n²) within the work cap.
- **2026-11-20.** `ADDMISSINGITEMS`, `SUBSTITUTEWITHINDEX`, `SAMPLE` (with an order key) and
  `TOPNSKIP` are evaluated (`crates/engine/src/preview_eval_pick.rs`, rules in
  [formats/dax-functions.md](../formats/dax-functions.md) "Evaluator coverage"); their four
  coverage-oracle entries agree, the other tests' values are documented, not oracle-checked.
  Unconfirmed choices: `SAMPLE`'s default order (ascending), where `SUBSTITUTEWITHINDEX` puts the
  index column (the first common column's place) and its error without a common column,
  `TOPNSKIP`'s tie rule (only identical rows come along).
- **2026-11-25** (branch `feat/dax-leftovers`). `ADDMISSINGITEMS` with `ROLLUPISSUBTOTAL` (and
  `ROLLUPGROUP`), the `ties` argument of `TOPNSKIP`, `OPENINGBALANCEWEEK`/`CLOSINGBALANCEWEEK`
  and the month, quarter and year balances over a model calendar (`preview_eval_calendar.rs`),
  wildcards in `SEARCH`/`CONTAINSSTRING`; the visual-calculation forms of the window functions
  are an error outside a visual calculation, as the reference says; without
  `utc_offset_minutes`, `NOW()`/`UTCNOW()` follow the process's local clock (the machine's time
  zone in the desktop app and the CLI). Rules in [formats/dax-functions.md](../formats/dax-functions.md)
  "Added on 2026-11-25". **Not oracle-checked**: no engine oracle was available
  (`BICRAFT_ORACLES_DIR` unset); unconfirmed choices: the `TOPNSKIP` ties reading, the order of
  the rows `ADDMISSINGITEMS` adds and its missing total row, a lone `~` in a wildcard pattern.
- **2026-11-25, calendars** (branch `feat/dax-calendars`). Calendar-based time intelligence over
  a model calendar (`preview_eval_calendar.rs`): `TOTALWTD`/`MTD`/`QTD`/`YTD`, `DATESWTD`/`MTD`/
  `QTD`/`YTD`, `STARTOF*`/`ENDOF*` (week to year), `FIRSTDATE`/`LASTDATE`, `PREVIOUS*`/`NEXT*`
  (day to year), `PARALLELPERIOD`, `DATEADD` with `extension` and `truncation`,
  `SAMEPERIODLASTYEAR`, `DATESINPERIOD` with `endbehavior`, `DATESBETWEEN`; tagged columns'
  sort-by columns cleared (balances too), time-related columns kept by `DATEADD` and
  `SAMEPERIODLASTYEAR`; the filter arguments of `ROLLUPISSUBTOTAL` and several
  `ROLLUPISSUBTOTAL` in one `ADDMISSINGITEMS`; calculated tables and columns on the local
  clock, with `model.refresh`'s `utc_offset_minutes`. Rules in
  [formats/dax-functions.md](../formats/dax-functions.md) "Calendar-based time intelligence".
  **Not oracle-checked** (`BICRAFT_ORACLES_DIR` unset); unconfirmed choices listed there (the
  page's text and its example disagree on time-related columns of another calendar; the reading
  of the `ROLLUPISSUBTOTAL` level filters; `ENDALIGNED` for a run of several days).
- **2026-11-25, `FORMAT` and nesting** (branch `fix/g30-format-calendar`). `FORMAT` reads a
  letter that is none of the reference's date, time or numeric characters as a literal, so a
  scaling comma before an unquoted suffix divides by 1000 (`"0,K"` of 1234 is `1K`); a nested
  calendar function (`PREVIOUSDAY(PREVIOUSMONTH(Cal))`) is an error naming the nesting, as the
  Power BI page's considerations say it is not supported. Rules in
  [formats/dax-functions.md](../formats/dax-functions.md). **Not oracle-checked**
  (`BICRAFT_ORACLES_DIR` unset); the engine's error text for the nesting is not known.
- **2026-12-01, engine verdicts** (branch `feat/desktop-checks-1201c`). The 2026-11-25 cases
  are recorded on Microsoft's engine (Power BI Desktop 2.160.1151.0, locale 1033): 417 queries in
  `crates/engine/tests/dax_leftovers/` (every query of `dax_calendar_tests.rs` and
  `dax_leftovers_tests.rs` plus probes of the open choices), checked by
  `leftovers_oracle_matches_the_engine`: 414 agree, 2 refused as listed, 1 known difference
  ([dax-oracle.md](dax-oracle.md) "Leftovers and calendars"). BIcraft was changed where the
  engine disagreed: calendar results keep a row per calendar row and per shifted position, with
  the primary columns finest first; `ENDALIGNED` moves only the period's last day; `DATESINPERIOD`
  from a date the calendar lacks gives every day, from a blank its first day; calendars without
  a Date category refuse `STARTOF*`/`ENDOF*`/`FIRSTDATE`/`LASTDATE` and shift by their finest
  period; `TOTAL*TD` and the balances keep the expression's type; `ADDMISSINGITEMS` adds nothing
  without show-all columns or at a level without a grouped show-all column, applies several
  filters of one level and takes cross-table combinations from a related table; `TOPNSKIP`
  counts rows (ties only with `DENSE` or an expression key, then `skip` is an error, and
  descending ties come last row first); `FORMAT` reads date letters after a digit as literals
  and drops a sign-less `E`. A stale cache hit in column resolution (keyed by an expression's
  address, which a freed argument could reuse) made some `ADDMISSINGITEMS` results flaky and is
  fixed. Rules in [formats/dax-functions.md](../formats/dax-functions.md).
- **2026-12-01, leftovers** (branch `fix/g30-leftovers`). The three items left are fixed and 93
  more engine verdicts recorded in `crates/engine/tests/dax_leftovers/` (Power BI Desktop
  2.160.1151.0): `SUMMARIZECOLUMNS` narrows a table's group-by columns only by the filters on
  that table's own columns, so a filter table on `Region` no longer narrows `Sales[Product]`
  (`sc-cross-treatas` and 19 `sc-own-` probes, the outer context and fact columns included);
  `ROLLUPADDISSUBTOTAL` takes several (column, name) pairs, rolled up from the last, and several
  of them cross their levels (`rus-two-cols` under `ADDMISSINGITEMS` and the `rus-sc-` probes);
  `FORMAT` with a date or time token before the first digit placeholder is a date format whose
  digits are literal (`"M 0"` of 5 is `1 0`), a date format keeps its first section, and other
  letters before the digits of a number format are literal (the `fmt-lead-` probes).
  `leftovers_oracle_matches_the_engine`: 508 / 510 agree, none refused. Rules in
  [formats/dax-functions.md](../formats/dax-functions.md).
- **2026-12-02** (branch `fix/g30-g65-g71`). Both known differences are fixed and 248 more
  engine verdicts recorded in `crates/engine/tests/dax_leftovers/` (Power BI Desktop
  2.160.1151.0): `ISSUBTOTAL` reads the innermost `SUMMARIZE` group binding its column and is an
  error elsewhere (`SUMMARIZECOLUMNS`, `ADDCOLUMNS`, measures, an iterator over the column's
  table…); a `FORMAT` literal between the decimal point and the fraction placeholders stays
  between the fraction digits; `ROLLUPADDISSUBTOTAL` takes its grand-total filter and level
  filters and `ROLLUPGROUP` groups in `SUMMARIZECOLUMNS` (a bare `ROLLUPGROUP` there is an error);
  `MINX`/`MAXX` over booleans is an error. `SUMMARIZECOLUMNS` over a both-direction relationship
  agrees with no change (`bidi-` entries). `leftovers_oracle_matches_the_engine`: 748 / 758
  agree, none refused. Rules in [formats/dax-functions.md](../formats/dax-functions.md).
- **2026-12-02, rest** (branch `fix/g65-g30-rest`). The known difference is fixed and 199 more
  engine verdicts recorded in `crates/engine/tests/dax_leftovers/` (Power BI Desktop
  2.160.1151.0; `rlc-`, `smp-`, `scr-`, `nv-`): a `SUMMARIZE` with `ROLLUP` used inside an
  expression keeps only the columns its reader uses, so rows equal on them at one level count once
  (`COUNTROWS` reads none and counts the levels; `FILTER`, `ADDCOLUMNS`, `TOPN` and `GENERATE`
  add the columns their expressions read; an expression reading the filter context or the data
  keeps every row; a measure or `CALCULATE` over such rows is an error); a `ROLLUP` level's rows
  come in the order of the values' first rows, the last column first; a measure on a subtotal row
  no longer filters the rolled-up columns; `ROLLUP` takes `ROLLUPGROUP` items, a bare
  `ROLLUPGROUP` in `SUMMARIZE` rolls up like `ROLLUP`, group-by columns may follow it, a second
  one is an error; `SAMPLE` without an order key is an error, as in the engine (no random
  sample); `ROLLUP` in `SUMMARIZECOLUMNS` is an error; `NONVISUAL` filters (on plain group-by
  columns only, else an error) narrow rows and measures but are not restored by `ALLSELECTED`;
  `SUMX`, `AVERAGEX` and `COUNTX` over booleans are errors. `leftovers_oracle_matches_the_engine`:
  957 / 957 agree, none refused, no known difference. Rules in
  [formats/dax-functions.md](../formats/dax-functions.md).
- **2026-12-03, closed** (branch `fix/g30-dax`). The four items left are settled with 123 more
  engine verdicts in `crates/engine/tests/dax_leftovers/` (Power BI Desktop 2.160.1151.0; `sxt-`,
  `nvv-`, `nlf-`, `rqo-`, `rgo-`): `SUMX`, `MINX` and `MAXX` over a table expression read the
  type of the column they iterate (a sum of an integer column is `int64`, of a Currency column
  `decimal`), through `SELECTCOLUMNS`, `ADDCOLUMNS`, `SUMMARIZE`, `SUMMARIZECOLUMNS`, `GROUPBY`,
  table constructors, `DATATABLE`, `GENERATESERIES`, joins, set functions and variables;
  `NONVISUAL(VALUES(col))` is an error only when `col` is not a group-by column (the earlier
  probe grouped by another column), which BIcraft already did; a filter table whose columns have
  no lineage filters nothing (in `CALCULATE`, `CALCULATETABLE` and `SUMMARIZECOLUMNS`, under
  `NONVISUAL` too) instead of being refused; `EXCEPT` or `INTERSECT` straight inside `NONVISUAL`
  is an error; `TOPN` and `CROSSJOIN` over subtotal rows as a query's output agree with no change
  (22 `rqo-` probes); each `ROLLUP` level's rows are ordered by the group-by columns in the
  table's column order, not the order written (`ROLLUPGROUP(Sales[Product], Sales[Region])`).
  `leftovers_oracle_matches_the_engine`: 1080 / 1080 agree, none refused, no known difference
  (seen red first: 1029 / 1075, 44 differing). `USER*`/`CUSTOMDATA`/`RAND*` stay refused by
  design (no user or random value to compare). Rules in
  [formats/dax-functions.md](../formats/dax-functions.md).
- **Effort.** M.
- **Depends on.** Nothing.

### G125. Query checks for agents (2026-12-02, closed 2026-12-03)

- **Status.** Closed 2026-12-03; BIcraft's own feature.
- **Left.** A read command that runs a query (or one step) and compares its output with an
  expected shape: columns and types, row count bounds, values of chosen rows, no errors. It
  returns each difference, so an agent can test the M it wrote and a test suite can keep
  queries from drifting.
- **Effort.** S.
- **Done (2026-12-03).** `query.check` ([mcp.md](mcp.md) `query.check`, in the command palette
  as "Check query output"): a read command that runs a query, or the query up to a step, as
  `query.preview` does and compares its output with an expected shape given in params: the
  columns by name and optionally type, in order or as a set; row-count bounds; the values of
  chosen cells by row index and column; no error cells. It returns `ok` and each difference with
  its kind, location, expected and actual values. At most `limit` rows are read (default 10000,
  at most 100000); the bounds and row indexes must fit in them. Covered by the hostile-params
  sweep and `crates/engine/src/query_check_tests.rs`.

### G123. Column lineage (2026-12-02, closed 2026-12-03)

- **Status.** Closed 2026-12-03; BIcraft's own feature. `query.dependencies` (G67) is per query.
- **Left.** From a visual field, a measure or a column, the chain back to the source: the DAX
  columns and measures it reads, the M steps that produce each column, the source column it
  starts from. A read command and a view in the UI.
- **Effort.** M.
- **Done (2026-12-03).** `model.lineage` ([mcp.md](mcp.md#column-lineage)), read-only, nothing
  evaluated: from a field (`Table[Column]`, `[Measure]`, `Sum(Table[Column])`), a measure, a
  column, or a visual (each bound field), a tree of the measures, columns and tables each DAX
  expression reads (the binder's references, as renames resolve them), the relationships a
  `RELATED`, `RELATEDTABLE`, `USERELATIONSHIP` or `CROSSFILTER` call crosses (for `RELATED` the
  shortest active path), and for each import column its query's steps
  (`bicraft_data::m::lineage`: renames, type changes, added, duplicated, split, combined and
  grouped columns, unpivots, expanded merges into the merged query, references to other queries,
  navigation) down to the source step, its column name there and its source calls labelled as
  `query.dependencies` labels them. What the M text does not show (an append, a join, a custom
  function) ends its branch as `unknown` with the reason. Bounded and acyclic: each object
  expanded once (`repeated`), `cycle` on an object met again on its own path, `truncated` at the
  depth (1 to 64, default 32) or at 2,000 nodes. The app's **Show lineage** (Data pane menu of a
  field or measure, model diagram menu of a column or measure, a visual's menu) draws it as an
  indented tree of collapsing lines reached with Tab, kinds and marks in words, English and
  French, with Copy as text. Tests (seen red with the rename, relationship and cycle handling
  disabled): `crates/data/src/m/tests_lineage.rs`, `crates/engine/src/lineage_tests.rs`,
  `crates/ui/src/tests/lineage_ui_tests.rs`.

### G122. Profile histograms (2026-12-02, closed 2026-12-03)

- **Status.** Closed 2026-12-03; BIcraft's own feature, from G67's profiling left.
- **Left.** `query.profile` gives the most frequent values only. Add a histogram by value range
  for number, date, datetime and duration columns, over the top 1000 rows or the entire data set,
  with a range picked from the histogram filtering the step.
- **Effort.** S.
- **Done (2026-12-03).** `query.profile {column}` gives the column's `histogram` ([mcp.md](mcp.md)
  `query.profile`; `crates/engine/src/query_histogram.rs`) over the rows `full` selects: at most
  20 bins chosen from the smallest and largest value only (numbers by 1, 2 or 5 times a power of
  ten, about ten bins, whole-number columns never below 1; dates and datetimes by the first
  calendar step from minutes to years giving at most 12 bins, weeks from Monday), each bin
  `[from, to)`, nulls and errors counted apart; the work is bounded by the distinct values the
  profile keeps. `query.apply_step`'s `filter_rows` takes a second condition, `and: {op, value}`
  (`each [C] >= a and [C] < b`), so a range filters the step with one step. The editor's column
  profile draws the histogram with the theme's accent, each bar a button labelled with its range
  and count; a click adds that filter step. Tests:
  `a_number_column_profile_has_a_histogram_with_nice_bounds_nulls_and_errors_apart`,
  `date_and_datetime_histograms_have_calendar_bounds_and_text_has_none`,
  `a_histogram_range_filters_the_step_with_one_filter_rows_step` (seen red first: no histogram;
  the second condition left out, 91 rows instead of 10) and the UI's
  `the_column_profile_draws_a_histogram_whose_ranges_filter_the_step` (seen red first: no
  Histogram). Durations load as numbers of days, so their histogram is in days and a range on
  one writes a step M refuses: moved to G143.

### G121. Step before and after (2026-12-02, closed 2026-12-03)

- **Status.** Closed 2026-12-03; BIcraft's own feature.
- **Left.** A view comparing the step shown with the one before it: rows removed and added (by
  count, and the first ones), columns added, removed, renamed or retyped, values changed in
  place. From two `query.preview` results, a read command agents can call too.
- **Effort.** M.
- **Done (2026-12-03).** `query.step_diff` ([mcp.md](mcp.md) `query.step_diff`;
  `crates/engine/src/query_step_diff.rs`): the step and the step before it read as
  `query.preview` reads them (at most `limit` rows each, default 1000), columns matched by name
  (added, removed, retyped; renamed when a column only before and one only after share position,
  type and values), rows matched by their whole value over the shared columns (retyped ones left
  out), removed and added with counts and the first five, whether the matched rows kept their
  order, and, when both steps have as many rows and the differing rows sit at the same places,
  the cells changed in place instead; `bounded` and `note` say when a step had more rows than
  read. The editor's View › Step changes switch shows it in a pane under the preview (EN, FR,
  the summary announced through a live region); the command's place is the Power Query editor
  menu. Tests: `crates/engine/src/query_step_diff_tests.rs` (seen red with the rename and
  in-place detection broken), the hostile-params sweep, and the UI's
  `view_step_changes_compares_the_step_shown_with_the_one_before_it` (seen red without the
  pane).

### G144. Bulk model editing (2026-12-03, closed 2026-12-03)

- **Status.** Closed 2026-12-03 (asked for by the maintainers the same day).
- **What was missing.** BIcraft edited many objects at once through `model.set_properties`,
  renames that rewrite DAX, `batch` and the TMDL view, but had no find and replace across the
  DAX the model stores and no way to create the same derived measure for many base measures in
  one step.
- **Done.** `model.replace_dax` (`crates/engine/src/replace_dax.rs`) searches the expressions
  `dax_rename::model_sites` lists (measures, calculated columns and tables by default;
  calculation items with their format strings and selection expressions, KPI expressions,
  user-defined functions, dynamic format strings, detail rows and row filters on request) as
  text or a regular expression of the `regex` crate (`$1`, `${name}` in the replacement), with
  case, whole word (no letter, digit or underscore beside the match) and a scope by kind, table,
  display folder (and the folders inside it) or name, or the preview's ticked `objects`. Every
  new expression is validated with the DAX binder against the model with all the changes made;
  a preview changes nothing (no undo step, no revision) and gives each object's expression
  before and after with the byte spans of the matches; apply refuses an invalid result, naming
  up to 20 objects, unless `force`, and writes everything as one edit. Caps: 10,000 objects,
  10,000-character patterns, 1 MB expressions, a 1 MB compiled regular expression; empty matches
  are skipped. `measure.from_template` (`measure_template.rs`) creates one measure per base
  measure (up to 1,000) from a DAX template with `{measure}` (`]` doubled), `{table}` (`'`
  doubled) and `{date}`, or BIcraft's own ready templates (`ytd`, `mtd`, `previous_year`,
  `year_over_year_percent`), the date column from `date_column` or the one table marked as a
  date table; name pattern, target table, display folder and format string inherited or set;
  `on_conflict` refuses (nothing created) or skips a taken name; validated, one undo step. The
  app's dialogs (`crates/ui/src/bulk_dialog.rs`): Find and replace in DAX (Modeling ›
  Calculations, the palette) with a preview list, matches highlighted with an accent background
  and an underline, a box per object and Apply; New measures from a template (Modeling ›
  Calculations, the palette, the Model explorer's menu on one or several selected measures)
  with Preview and Create; EN and FR; results said in the status bar's live region. Tests
  (`crates/engine/tests/model/bulk_dax_tests.rs`, 12, seen red first: the commands did not
  exist; `crates/ui/src/tests/bulk_ui_tests.rs`, 3), both commands in the hostile-params sweep
  with valid baselines. Docs: [mcp.md](mcp.md), README and [FEATURES.md](../dev/FEATURES.md)
  "Edit a model in bulk".
- **Left, not part of this gap.** The search reads DAX as text: a match inside a string or a
  comment is replaced too (the preview shows it). An expression that was already invalid and is
  changed is refused like a new error (pass `force` or untick it).

### G143. Duration columns read as numbers (2026-12-03, closed 2026-12-05)

- **Status.** Closed 2026-12-05; found while closing G122.
- **Left.** An M `duration` column loads as a decimal number of days (as a column of the model
  holds it), and the loaded table kept no trace of its M type (only date and time columns kept
  theirs, `TableData::date_kind`). So `query.preview` and `query.profile` showed it as `double`,
  its histogram was a number histogram in days, and the editor's number filters and a histogram
  range on it wrote `[C] >= 1.5`, which M refuses for a duration (a duration compared with a
  number). Keep the M duration type with the loaded columns (as the date kinds are kept, in every
  load path), show it in the preview, and write `#duration` literals in filters on such columns.
- **Effort.** S.
- **Done (2026-12-05).** `DateKind` has a `Duration` variant, kept by `TableData::date_kind` in
  every load path that kept the date kinds (typed `#table`, `Table.TransformColumnTypes`, typed
  `Table.AddColumn` and `Table.RenameColumns` through `coltypes`, the evaluator's table, the CSV,
  Excel, Parquet, JSON and connector fast paths, and `Table.Schema` in a schema refresh). The
  stored values are unchanged: a duration is still a `double` number of days. `query.preview`
  and `query.profile` give the column `date_kind: "duration"` (the profile's columns and its
  `column` profile, not only the preview), while its `data_type` stays `double` and its
  histogram stays the number histogram in days. `query.apply_step` reads the column types at
  the step it inserts after (the same static type declarations) and writes numbers on a
  duration column as `#duration(...)` literals in `filter_rows` (both conditions) and
  `filter_values`, so the editor's number filter, filter-menu value list and histogram range
  evaluate; `{"duration": days}` is accepted as an explicit value, and the settings gear reads
  the literal back as its days. Number columns are unchanged. Tests (seen red first: no
  `date_kind`, and the filter step wrote `[D] >= 1.5`, which fails to evaluate):
  `crates/data/src/m/tests_check.rs` (duration declarations),
  `crates/data/src/m/tests.rs` (durations load as days and keep the type),
  `crates/data/src/m/tests_transform_more.rs` (durations in filters write `#duration`, negative
  and out of range), `crates/engine/src/query_transforms_tests.rs` (preview, number filter,
  histogram range, value list, settings read back, explicit value) and
  `crates/engine/src/query_profile_tests.rs` (profile shows the duration and a histogram range
  filters the step).

### G140. Power Query editor at 10 M rows (2026-12-02, closed 2026-12-06)

- **Status.** Closed 2026-12-06. The preview of a query's last step after a `Table.Sort` took
  5.08 s from a 1 M-row CSV file, 6.72 s from PostgreSQL at 1 M rows and 75.0 s with 5.64 GB at
  10 M rows; a full column profile takes 4.63 s (CSV) and 3.18 s (PostgreSQL) at 1 M rows,
  33.9 s and 3.36 GB at 10 M (measured, [benchmarks-log.md](benchmarks-log.md#recent-features-2026-12-02)).
  The first and edited steps preview in 0.03–0.12 s.
- **Fixed on 2026-12-03.** The first rows of a sort keep the best `n` rows while the rows go by
  (a bounded heap, ties in input order) instead of ordering every row, and a `Table.AddColumn`
  under the sort whose column the sort does not name runs after it on those rows only
  (`crates/data/src/m/eval/prefix.rs`, `lib::table::top_rows`). With a connector allowed, the
  first-rows evaluation now runs too, taking exact row counts only and folding the row limit
  into a remote table, also with the privacy firewall on (the default; each binding read for its
  first rows is a firewall step, so the same requests are refused): the editor's last step on PostgreSQL becomes one query with the filter,
  `ORDER BY "Montant" DESC NULLS LAST` and `LIMIT 1001` (the server runs it in 0.07 s at 1 M
  rows and 0.37–0.67 s at 10 M, timed with `psql`; the bench case through BIcraft was not rerun,
  the bench role's credentials were not available to the agent). `editor.csv.last` at 1 M rows:
  4.66 s (4.41–4.84 s), peak 0.91 GB, against 5.08 s and 1.28 GB (indicative, 5 runs): the
  rest is the evaluator reading the CSV file, typing and filtering every row in M values.
  [formats/data-sources.md](../formats/data-sources.md) *First rows only* and *Query folding*.
- **Done (2026-12-06).**
  - **A sort over a CSV file** reads the file in regions of 8 MiB and runs each region's rows
    through the row-wise steps under the sort (filter, added, typed, renamed and removed
    columns) into the same bounded heap (`crates/data/src/m/eval/stream.rs`,
    `lib::table::TopRows`): the region is parsed by `Csv.Document` itself, so its values are the
    whole evaluation's M values (error values stay error values, not the fast CSV path's typed
    cells), it starts at a record boundary of the file's dialect (`QuoteStyle` included, so a
    quoted line break is not cut), and the file's first record is put before each region's rows
    when the first step promotes the headers, so the columns keep the file's names. A CSV file
    larger than `max_bytes` now previews after a sort, and the memory is the heap's and one
    region's (a UTF-16 file, or a file whose rows do not decode a region at a time, keeps the
    whole read). Any other step under the sort keeps the whole read, capped as before. Tests, both
    seen red first (refused at the byte cap with streaming turned off):
    `the_first_rows_of_a_sort_of_a_csv_file_are_those_of_the_whole_read`
    (`crates/data/src/m/tests_prefix.rs`: a filter, an added column, a type change with a
    conversion error, ascending, descending and tied sorts, the columns named by the file's
    first record, a quoted line break inside a field — each compared with the whole evaluation,
    error values included) and `a_sorted_step_of_a_csv_file_over_the_byte_cap_previews`
    (`crates/data/src/m/tests_large.rs`).
  - **A database query's full profile** streams through `Source::fetch_chunked`, as the refresh
    reads it (`load_m_streamed_counting`, `fastremote::value`): the rows are counted column by
    column as the source sends them and never held, where a folded query used to build its whole
    table first (3.36 GB at 10 M rows). Test `a_connectors_full_profile_streams_in_chunks`
    (`crates/data/src/m/tests_connect.rs`, seen red first: the sink got the whole evaluation as
    one chunk) requires the fake connector's two chunks, and the same rows, columns and error
    counts as the whole evaluation.
  - Measured 2026-12-06, indicative (5 runs at 1 M rows, 3 at 10 M), with other agents' builds
    on the machine:
    `editor.csv.last` at 1 M rows 4.36 s (4.17–4.60 s), peak 177 MB, against 4.66 s and 0.91 GB
    on 2026-12-03; the 348 MB, 10 M-row file, refused before, 44.9 s (41.9–45.6 s), peak 173 MB
    ([benchmarks-log.md](benchmarks-log.md#after-g140-a-sort-over-a-csv-file-2026-12-06)). The
    database profile was not rerun through BIcraft (the bench role's credentials were not
    available); the connector test above covers its streaming.
- **Effort.** M.

### G136. Parquet load speed (2026-12-02, closed 2026-12-07)

- **Status.** Closed 2026-12-07: a Parquet file of 1 M and of 10 M rows loads in under a fifth of a second.
  Done in steps on 2026-12-03 (G135's work), twice on 2026-12-06 (the parallel decode, then the
  typed columns below) and twice on 2026-12-07 (text on several threads, then packed chunks). A
  1 M-row refresh from `Ventes.parquet` took 1.73 s against 0.72 s from the same rows as CSV;
  its load phase 1.24 s against 0.28 s (×4.4), peak 0.43 GB against 0.26 GB (measured
  2026-12-02, [benchmarks-log.md](benchmarks-log.md#recent-features-2026-12-02)). Since 2026-12-03 a
  query that is `Parquet.Document` of a file, with or without one `Table.TransformColumnTypes`
  step, takes a fast path (`crates/data/src/m/fastparquet.rs`,
  [formats/parquet.md](../formats/parquet.md) *Large files*): no M row per record, row group by row
  group into the refresh's sink. Indicative, one machine shared with another agent: 1 M rows
  1.36 s, load 0.85 s, peak 0.25 GB; 10 M rows 13.5 s, load 9.8 s, peak 1.28 GB (CSV 7.5 s,
  1.27 GB).
- **Done (2026-12-06, parallel decode).** The reader decodes a row group's columns each on a thread of its own,
  the next row group is read and decoded on a thread of its own while the current one is
  converted, and the fast path converts the columns on their own threads; the columns decoded at the same time charge one shared text budget. Plain integers,
  doubles, texts, dates and currencies (a `DECIMAL` of at most 4 decimals) load straight into
  the cell, without an M value; an uncompressed page is no longer copied, a page whose
  definition levels are all defined skips the per-value interleaving, and bit-packed groups of
  8 values are unpacked from one read. Tests
  `a_parallel_parquet_load_keeps_the_rows_in_order` (each row group's chunk at its place across
  three groups, nulls and every converted type, the fast path's table equal to `Table.Buffer`'s)
  and the extended `a_parquet_file_with_a_type_step_streams_with_the_evaluator_values`, both
  seen red first against a swapped row group and a wrong decimal. Measured with
  `cargo run --release -p bicraft-data --example parquet_load_bench -- [ROWS] [DIR]`, 3 runs,
  medians, indicative (this machine while other agents built): 1 M rows load 0.178 s
  (0.159–0.184 s) against 0.747 s before the change, CSV 0.192 s; 10 M rows load 0.912 s
  (0.881–0.917 s) against 1.688 s, CSV 1.862 s; the reader alone 0.124 s and 1.111 s. The fast
  path is now faster than the CSV one on these rows.
- **Done (2026-12-06, typed columns).** `bicraft_parquet::Reader::read_group_typed` decodes a
  column chunk straight into typed buffers (`ColumnValues`: integers, doubles, dates, times,
  timestamps, decimals and bytes, with a validity mask), so no `bicraft_parquet::Value` is built
  per cell; text is `TextValues`, a dictionary decoded once and one `u32` code per row when the
  chunk has a dictionary page, or the rows' bytes in one buffer with the start of each for plain
  pages. The fast path converts those buffers straight into the loaded cells. Two row groups are
  decoded, converted and built into a chunk at once when a group's columns leave cores free
  (`fastparquet::group_threads`, one reader per worker, a window of one group per worker plus
  the one handed over); the chunks go to the sink in the file's order, and at most three row
  groups are held (two being decoded and converted and the one handed over; two without a
  sink, which keeps the rows). The typed path charges the same text budget as the `Value` decode: a dictionary's
  entries once plus one text per row for a dictionary-encoded page, and each value once for a
  plain page. Tests: the typed twin
  `every_encoding_codec_and_page_version_decodes_to_the_same_typed_columns` (every physical
  type, encoding, codec, page version and null pattern: the typed values equal the `Value`
  decode's, dictionary text as a dictionary and plain text as offsets and bytes),
  `a_wide_decimal_decodes_to_the_same_typed_values_in_every_page`,
  `plain_text_and_a_wide_decimal_load_as_the_evaluator_makes_them`, and typed assertions in
  `caps_are_enforced` and `columns_decoded_in_parallel_share_one_text_total`; each seen red
  first (a changed integer, an uncharged page's text, a wide decimal's row across pages, a date
  off by a day, and chunks taken in the order the threads finish). Measured with
  `cargo run --release -p bicraft-data --example parquet_load_bench -- [ROWS] [DIR]`, 3 runs,
  medians, indicative, same machine: 1 M rows load 0.121 s (0.120–0.137 s across four
  rounds; the typed reader alone 0.031 s), 10 M rows load 0.582 s (0.574–0.631 s; the typed
  reader alone 0.31 s, the `Value` reader 1.03 s), against 0.165 s and 0.908 s before this
  stage. A review on 2026-12-07 fixed three faults of this stage, each with a test seen red first:
  a row group that failed (or needed the evaluator) while the other worker waited for room left
  that worker waiting and the load hung (`a_failing_row_group_stops_a_parallel_parquet_load`);
  a `DELTA_BYTE_ARRAY` text page was built without a budget, so a page of long repeated
  prefixes could build far more text than the cap before it was refused, and plain pages'
  charge was untested (`a_text_column_charges_the_typed_decode_as_the_value_decode`); a
  dictionary-encoded page without values was refused where the `Value` decode reads blanks
  (`an_all_blank_dictionary_page_without_values_decodes_to_blanks`).
- **Done (2026-12-07, text on several threads).** A text column loaded straight (declared text,
  no type step) of at least 65 536 rows is made row range by row range on several threads
  (`fastparquet::parallel_text`), and with a sink each worker builds the chunk the sink takes
  (`fastload::table`, its type checks included) instead of the main thread. Tried and dropped
  because they lost: four row groups at once instead of two (10 M rows 0.55–0.59 s against
  0.52–0.55 s: more threads making text slow the main thread's frees), and the text split on 2
  or 10 threads instead of 5. Tests: `a_parallel_parquet_load_keeps_the_rows_in_order` now also
  checks each chunk's date kinds (seen red when the worker built the chunk without them); the
  parallel text path is the one the existing tests take (in tests from 64 rows), seen red with a
  row range shifted by one. Measured with the bench above, medians of 3 runs, indicative, same
  machine: 1 M rows load 0.091–0.106 s across five rounds (0.119 s before this step), 10 M rows
  0.52–0.55 s (0.586 s before).
- **Done (2026-12-07, packed chunks).** The chunk a refresh takes may hold packed columns
  (`bicraft_data::Chunk`, `Values`; `bicraft_data::m::load_m_chunks`, which the refresh calls):
  the Parquet fast path's workers hand a text column read as a dictionary as its distinct values
  and one code per row (`CodedColumn::extend_dictionary` looks each dictionary entry up once,
  when a row first uses it, and moves it in), and whole numbers, doubles, dates and a currency's
  exact ten-thousandths as one machine number per row with a blank flag (moved without a copy
  when no row is blank); a column with a row the typed path does not load straight stays one
  cell per row. The refresh maps a chunk onto the model's columns with
  `bicraft_data::conform_chunk` (`conform`'s lookup and conversions; a coded column converted by
  its distinct values, an error named at the first row holding a failing value) and appends
  each column to its coded column on a thread of its own (`pbix_struct::chunk_at`,
  `append_values`). With the thread that takes the chunks almost idle, a packed load takes up to
  five row groups at once (`fastparquet::group_threads`: 0.214 s with two, 0.166 s with five,
  0.163 s with six at 10 M rows). Every other path is unchanged: CSV, Excel, JSON and database
  chunks arrive as cells, and `load_m_chunked`, the column profile and the editor take one cell
  per row. Tests: `packed_parquet_chunks_hold_the_rows_of_the_cell_chunks` (each packed form,
  blanks, date kinds, chunk by chunk equal to the cell chunks and end to end to `Table.Buffer`'s
  table; seen red with a date off by a day and with blank rows given their dictionary code) and
  `packed_chunks_map_onto_the_columns_as_their_cells` (packed chunks against the cell mapping
  over two chunks, conversions to other types, one source read by several columns, a missing
  source, the same error at the same table row; seen red with the row offset dropped and with a
  currency column kept as is under a double column); the caps tests pass unchanged (the reader
  charges the text budget before anything is packed). Measured with
  `cargo run --release -p bicraft-data --example parquet_load_bench -- [ROWS] [DIR]` (`parquet
  load` is now the refresh's packed load; `parquet load (cells)` the one-cell-per-row load),
  medians of 3 runs, two rounds, indicative, this machine: 1 M rows 0.042–0.044 s (cells
  0.092–0.096 s), 10 M rows 0.163–0.174 s (cells 0.53–0.56 s). A full refresh (`bicraft-cli refresh` of a PBIX whose one table reads the 10 M file, the six
  columns declared, three runs of each binary interleaved): 9.84–10.55 s against 13.01–13.99 s
  before this stage, its load phase 1.58–1.72 s against 4.82–5.02 s; peak working set 3.79 GB
  both (reached while encoding, which now takes most of the refresh).
- **Before this stage (2026-12-07).** Where the 10 M load goes (timers in a scratch build): the main thread spends about
  0.44 s of 0.6 s in the sink, which drops each chunk, and almost all of that is freeing the
  text cells, one `String` per row (14–46 ms per million rows, the slow end while the workers
  allocate the next group's); the workers' decode (about 35 ms per group) and conversion are
  off that path. With the text cells removed (a scratch build that codes the dictionary instead,
  not a correct load) the 10 M load still takes 0.27–0.33 s: the chunks hold 32 bytes per cell
  (`CellValue`), 1.9 GB written for 10 M rows of six columns. Going faster at 10 M therefore needs chunks whose columns are not one `CellValue` per row: a text column as its distinct
  values and codes (`bicraft_vertipaq::coded::CodedColumn`, which the refresh builds anyway),
  numbers as typed arrays, through the chunked load's API (`m::load_m_chunked`) and the
  refresh's mapping of a chunk onto the model's columns (`pbix_struct::calculated_table_at`,
  `bicraft_data::conform`, both per value today; a coded column can be mapped by its distinct
  values with `CodedColumn::map_distinct`). Changing `CellValue::Text` itself touches 74 files.
  Polars was not installed, so not measured.
- **Effort.** M.

### G139. Database refresh time and memory (2026-12-02, closed 2026-12-07)

- **Status.** Closed 2026-12-07: the load phase is within 1.5× of the time the server takes to
  send the rows, from both databases. Partly fixed 2026-12-03. A 10 M-row refresh took 28.0 s and 4.71 GB from
  PostgreSQL, 23.3 s and 3.68 GB from MySQL, against 7.5 s and 1.27 GB from the same rows as CSV
  (measured, [benchmarks-log.md](benchmarks-log.md#recent-features-2026-12-02)). The load phase was
  25.1 s from PostgreSQL and 20.0 s from MySQL; the encoding (2.7 s) and the write are the same
  as from CSV.
- **Done (2026-12-03).** A query whose value is a folded table not read yet streams into the
  refresh: the connectors hand the rows over in chunks of 65,536 as they arrive
  (`Source::fetch_chunked`), each value goes straight into its column with the conversions the
  evaluator and the load make (a plain number, text or date without building an M value; any
  other through the general path), and each chunk is coded and dropped
  (`crates/data/src/m/fastremote.rs`). PostgreSQL decodes data rows in place from one reused
  message buffer. The table loaded is the evaluator's, error values and the first error
  included (tests `a_folded_query_streams_into_the_load_chunk_by_chunk`,
  `rows_stream_in_chunks` of both fake servers, seen red first, and
  `the_direct_conversion_loads_what_the_general_path_loads`). Measured on 2026-12-03, 3 runs,
  indicative (other agents were building; the CSV refresh took 9.50 s against 7.52 s on
  2026-12-02): PostgreSQL 21.25 s and 1.27 GB, MySQL 21.61 s and 1.28 GB, CSV 9.50 s and
  1.29 GB. The peak is now the CSV one; before the change, the same conditions gave 35.78 s and
  3.67 GB (PostgreSQL) and 30.60 s and 3.66 GB (MySQL).
- **Left on 2026-12-03.** The load phase still takes 17.6 s (PostgreSQL) and 17.7 s (MySQL) against 5.6 s from
  CSV in the same runs: the server sends the rows in about 5.5 s on its own; the rest is decoding
  each value into a `RemoteValue` (a `String` for every text and decimal) and the row-wise
  hand-over. Decoding wire values straight into the coded columns, and the binary or
  compressed transfer of MySQL, would close it. The databases ran on the same machine (WSL2),
  so their timings include the server's work.
- **Done (2026-12-07).** Streamed rows reach the refresh as packed columns: the PostgreSQL
  (text and binary formats) and MySQL (text protocol) connectors decode each value from the
  message buffer into its column (`Source::fetch_columns`, `connect::ColumnChunks`,
  `crates/data/src/m/wire.rs`), a text or decimal as the bytes it arrived in, without a
  `RemoteValue`. A column of a declared type whose values all load as they are goes to the
  refresh packed (whole numbers, doubles, exact decimals and dates as typed arrays with their
  blanks; texts and logicals as distinct values and codes, a text looked up by its bytes,
  `CodedColumn::push_str`); a value that needs the general conversion turns its column into
  cells for that chunk. The refresh appends a chunk on a thread of its own while the next one
  is read. The table loaded is the evaluator's (tests `values_written_by_column_load_as_rows_do`,
  400 random tables against the rows path and the evaluator, a text over the cap included, seen
  red with the cap loosened; `rows_decoded_into_columns_load_as_the_general_path` of both fake
  servers, with hostile answers giving the same errors as the rows path, seen red with the
  connectors handing rows over; `text_pushed_by_reference_codes_as_text_pushed_by_value`, seen
  red with a different hash; `a_folded_query_streams_into_the_load_chunk_by_chunk` now checks a
  sink error still stops the read, seen red with the worker's error dropped). A decimal `-0`
  read as a double now loads as 0, as the evaluator does (seen red in
  `the_direct_conversion_loads_what_the_general_path_loads`). Measured on 2026-12-07, 10 M rows,
  3 runs, indicative (another agent's tests were running): PostgreSQL 10.99 s (10.69–11.16 s),
  load 6.05 s, peak 1.27 GB, against 21.29 s (21.29–21.82 s), load 16.4 s before; MySQL
  12.76 s (12.51–12.86 s), load 7.95 s, peak 1.27 GB, against 24.31 s (24.29–25.22 s), load
  19.7 s before ([benchmarks-log.md](benchmarks-log.md#after-g139-2026-12-07)).
- **Effort.** M.

### G142. Export data at scale (2026-12-02, closed 2026-12-08)

- **Status.** Closed 2026-12-08: an export past the general evaluator's 20,000 combinations is
  written instead of refused when the visual is grouped by one or several tables' columns in
  their order, or sorted by a value the row-by-row evaluator computes; the shapes still refused or slow
  moved to [G159](../gaps-open.md#g159-export-data-of-the-general-evaluators-measures-remaining-shapes-2026-12-08).
  Fixed in parts on 2026-12-03 (two), 2026-12-07 (a third) and 2026-12-08 (a
  fourth, a fifth and a sixth). Measured case: `visual.export_data` of a table
  visual of every `Ventes` column (one row per fact row) took 2.04 s to CSV (30,000 rows written)
  and 3.08 s to XLSX (150,000) from a 1 M-row table, and was refused at 10 M rows ("more than
  20000 combinations of grouping values to evaluate") (measured,
  [benchmarks-log.md](benchmarks-log.md#recent-features-2026-12-02)).
- **Done (2026-12-03).** A visual of columns only (no measure or aggregation, no measure filter,
  visual calculation, "Show value as" or items with no data) is exported without grouping every
  row: the row-by-row evaluator ranks each column's values once in the visual's order (its saved
  sort, else its columns in field order, ties by the next columns) and keeps the first 30,000 or
  150,000 distinct rows while the rows stream by (`preview::Eval::top_rows`); when a column's
  order is not strict (two values sort as equal) it groups every row as before. The rows written
  are those of the full evaluation (tests `a_columns_only_export_writes_the_rows_the_visual_shows`,
  `an_export_past_the_grouping_caps_writes_the_first_rows_in_the_visual_order`, seen red first:
  the refusal above). Distinct rows are counted up to 2,000,000; past that `total_rows` is null
  and the warning says "more than 2000000". Measured on 2026-12-03 (3 runs, indicative: another
  agent may have been running): 1 M rows CSV 0.28 s, XLSX 1.72 s; 10 M rows CSV 0.92 s, XLSX
  2.29 s ([benchmarks-log.md](benchmarks-log.md#recent-features-2026-12-02), "After G142 and G138").
- **Done (2026-12-03, second part).** An export with measures or aggregations that the
  row-by-row evaluator computes (sums, counts, averages and the like of columns, and arithmetic
  on them), all over one table, past the general evaluator's 20,000 combinations (which it now
  stops counting at 20,001 instead of listing every one first, `combos_table`):
  - in an order of its grouping columns only (its saved sort or its columns' order, ties by the
    other columns), the groups are found in that order while the rows stream by, each with its
    accumulators, the first ones only (`preview::Eval::first_groups`: a quarter more groups than
    rows wanted, another pass for the next ones when blank rows were dropped), so neither every
    group nor every group's row is kept, at any table size; `total_rows` is null when rows are
    left out (the warning says "more than 30000");
  - in an order of a value (a measure, an aggregation), every group is aggregated keeping only its
    key and accumulators (counted at 128 bytes a group instead of 512, so up to 8,000,000 groups
    instead of 2,000,000, or what a memory limit admits), each group's row is made and only the
    first 30,000 or 150,000 in the visual's order are kept, sorted and cut each time twice as
    many are held (`preview::Eval::best_rows`); `total_rows` is counted.
  The rows written are the full evaluation's, blank rows dropped as the visual drops them (tests
  `an_export_with_a_measure_past_the_grouping_caps_writes_its_first_rows`, seen red first: the
  refusal; `an_export_with_values_writes_the_rows_the_visual_shows`, eight visuals against the
  full row-by-row evaluation). Measured on 2026-12-03 (3 runs, indicative, other agents were
  building): a table of `Ventes[Date]`, `Ventes[ClientKey]` and `[Total]` (about one group per
  row) to CSV, 1 M rows 3.98 s to 0.20 s, peak 312 to 228 MB; 10 M rows (beyond 2,000,000 groups)
  1.08 s; `Ventes[ClientKey]` and `[Total]` sorted by `[Total]`, 1 M rows 0.23 s to 0.14 s, 10 M
  rows 2.23 s (1,000,000 groups) ([benchmarks-log.md](benchmarks-log.md#after-g142-measures-2026-12-03)).
- **Done (2026-12-07, third part).** A measure the row-by-row evaluator refused is read the same
  way, past the general evaluator's 20,000 combinations, when it is built from:
  - an iterator over the aggregated table or one of its columns (`SUMX`, `AVERAGEX`,
    `COUNTX`/`COUNTAX`, `MINX`, `MAXX`, over the table or `FILTER(table, predicate)` with a
    constant comparison, an `IN` list or an `AND` of them), its expression computed per row from
    the table's columns (arithmetic, `DIVIDE`, `BLANK`, `MIN`/`MAX` of two);
  - `CALCULATE(<aggregate>, <filter arguments on that table's columns>)`: a constant comparison,
    `<>`, an `IN` list, `KEEPFILTERS`, several arguments AND-ed;
  - `COUNTROWS(<that table>)` and `COUNTROWS(FILTER(<that table>, predicate))`, counting the
    rows the group's filter context leaves (added 2026-12-07; a report of a blank per group
    during G142 came from that task's own uncommitted compiler, not from the general
    evaluator);
  - `DIVIDE` and the arithmetic of those.

  `Compiler` (in `preview`) keeps the filter arguments a leaf aggregates under (`Leaf::keep`,
  `Cond` trees), compiles an iterator's expression into the same `Ir` the measures' arithmetic
  uses over the table's columns (`Row`), and the scan paths (`Eval::first_groups`,
  `Eval::leaf_accs`, through `LeafRead`) give the accumulators a per-row value instead of a
  column's code (`add_value`): a Currency expression is summed in 1/10 000 units exactly, as a
  Currency column is. A filter argument on a column the visual groups or filters by, or on a
  relationship's key, is not the same as keeping the rows that hold it (a filter argument
  replaces that column's filters instead of narrowing them), so such a measure keeps the general
  evaluator's answer, as do a measure that refers to itself, an iterator over another table, an
  iterator over a text or logical column, and every other function (`IF`, `SWITCH`, time
  intelligence, `RELATED`…). The export's rows are the full row-by-row evaluation's and, any
  order, the general evaluator's (tests
  `an_export_with_an_iterator_or_a_filtered_measure_writes_the_rows_the_visual_shows` (ten
  visuals: blanks, ties, a filter that removes every group's rows, sorts by a column and by a
  value), `an_export_with_a_currency_iterator_writes_the_visuals_values_exactly`,
  `an_export_with_an_iterator_over_the_grouping_cap_writes_the_rows_the_visual_shows` and
  `an_export_with_an_iterator_past_the_grouping_caps_writes_its_first_rows`, the last two seen
  red first: "more than 20000 combinations of grouping values to evaluate";
  `an_iterator_bicraft_does_not_stream_keeps_the_old_path` pins the shapes that keep the old
  path). The general evaluator's own answers were checked against `dax.evaluate` on a grouped
  visual for `COUNTROWS(FILTER(…))`, `SUMX(FILTER(…))`, `COUNTROWS(VALUES(…))`,
  `COUNTROWS(ALL(…))` and `CALCULATE(COUNTROWS(…), FILTER(…))`, with groups that keep none,
  some and all of their rows (`a_grouped_visual_counts_the_rows_its_filter_keeps`, which also
  compares the export and the row-by-row evaluator with both); `COUNTROWS(FILTER(…))` past the
  20,000 combinations streams too (`an_export_with_counted_rows_streams_past_the_grouping_cap`,
  seen red first: the same refusal). Measured on 2026-12-07 (3 runs, indicative, no other build
  running): a table of
  `Ventes[Date]`, `Ventes[ClientKey]`, `[Total SUMX]` (`SUMX(Ventes, Ventes[Quantite] *
  Ventes[Montant])`) and `[Total grosses]` (`CALCULATE(SUM(Ventes[Montant]),
  Ventes[Quantite] >= 2)`, about one group per fact row) to CSV, 1 M rows 0.27 s and XLSX 1.57 s,
  10 M rows CSV 0.71 s and XLSX 2.70 s, peak 1.66 GB, the model's columns; both sizes were
  refused before (1 M: the 20,000 combinations; 10 M: "the measures need more work than the
  preview allows") ([benchmarks-log.md](benchmarks-log.md#after-g142-iterators-2026-12-07)).
- **Done (2026-12-08, fourth part).** Past the general evaluator's 20,000 combinations, an export
  also streams:
  - `IF`, `SWITCH` (on a number, or `SWITCH(TRUE(), …)`), `COALESCE`, `ISBLANK`, comparisons of
    numbers, `AND`/`&&`, `OR`/`||` and `NOT` over a group's aggregated values (`IF([Total] > 0,
    [Total] / [Qte])`), compiled into the measures' `Ir` (`Ir::If`, `Ir::Coalesce`, `Pred`) and
    evaluated once per group from its accumulators. A comparison of a text, a logical value or a
    date (the minimum or maximum of such a column) and a text result keep the general evaluator.
    A value that is not blank where its aggregations are (`COALESCE(SUM(…), 0)`, `SUM(…) + 1`)
    shows a row for every group of the aggregated table, as the general evaluator lists them;
    the row-by-row evaluator does so only when that table holds every grouping column and no
    relationship ends on it (so it has no blank row), and leaves the others to the general
    evaluator (before, it dropped the groups whose rows gave no aggregation a value);
  - `RELATED(Table[Column])` in an iterator's expression over the fact (`SUMX(Ventes,
    Ventes[Quantite] * RELATED(Produit[PrixCatalogue]))`) through active many-to-one
    relationships: each code of the fact's key column is looked up once in the related table
    (`Eval::related_view`, `Reach::code_of`) and the row streams its key's value;
  - values over several tables (a fact's measures and its dimension's, grouped by columns every
    one of those tables reaches), in an order of the grouping columns: each table's rows stream
    by in turn, its first groups kept with their accumulators, and the first groups of them all
    are handed over (`Eval::first_groups`, `GroupPass`), instead of grouping every combination.
  The rows written are the general evaluator's and the full row-by-row evaluation's (tests
  `an_export_with_conditions_over_aggregates_writes_the_rows_the_visual_shows`,
  `an_export_with_related_values_writes_the_rows_the_visual_shows` and
  `an_export_with_values_over_several_tables_writes_the_rows_the_visual_shows`: blanks, groups of
  a blank value, ties in a sort by a value, a visual filter; seen red with the every-group rule
  or the related lookup broken), and the shapes past the caps are exported instead of refused
  (`an_export_with_conditions_or_related_values_past_the_grouping_caps_writes_its_first_rows`,
  `an_export_with_values_over_several_tables_past_the_grouping_caps_writes_its_first_rows`, seen
  red first: "more than 20000 combinations of grouping values to evaluate");
  `a_value_bicraft_cannot_group_exactly_keeps_the_general_evaluators_answer` pins a
  `COALESCE(SUM(…), 0)` grouped by a dimension (the category no sale reaches shows 0, seen red
  without the rule) and the refusals of a text result and a comparison of texts. Measured on 2026-12-08 (3 runs, indicative,
  another agent's gate started during the runs): a table of `Ventes[Date]`, `Ventes[ClientKey]`,
  `[Prix moyen si]` (`IF([Total] > 100, [Total] / [Qte])`) and `[Total catalogue]` (`SUMX(Ventes,
  Ventes[Quantite] * RELATED(Produit[PrixCatalogue]))`) to CSV, 1 M rows 0.18 s (229 MB), 10 M
  rows 0.88 s (1.66 GB), refused at both sizes before
  ([benchmarks-log.md](benchmarks-log.md#after-g142-conditions-2026-12-08)).
- **Done (2026-12-08, fifth part).** A measure only the general evaluator computes (time
  intelligence, a `CALCULATE` filter argument on a grouping column, `IF` inside an iterator, a
  text result, an iterator over another table…) is exported past its 20,000 combinations, or past
  its work and time cap (which the first export of a session can reach while it loads the
  columns), when the visual's grouping columns are all in one table and its order is theirs (its
  saved sort or its columns' order, ties by the other columns, each column's values in a strict
  order): the table's distinct combinations are found in that order while its rows stream by, a
  batch at a time (a quarter more than the rows wanted, then twice as many again when rows were
  dropped as blank), plus its blank row when the general evaluator lists it, and each is
  evaluated as the general evaluator evaluates a candidate (`preview::general::first::first_rows`,
  `candidate_row`), until the 30,000 or 150,000 rows are made. Two exact cache rules make a group
  cheap after the first: the grouping columns' distinct values in a group's context are its own
  codes (a row holds them), recorded instead of scanned (`Engine::seed_values`; `DATESYTD` and
  `SAMEPERIODLASTYEAR` read them), and a grouped aggregation too large for one scan keeps the
  order's leading columns' filters in its base (`Engine::slow`), so one cached scan serves every
  group of a date. Bounded: each group has the preview's work cap and the export stops at its time
  budget (120 s) with the rows made, `truncated: true` and the warning "the visual's values took
  more than 120 s to compute; the CSV file holds its first N rows" (`Total::Stopped`). The rows
  are the full general evaluation's (test
  `an_export_the_general_evaluator_computes_writes_the_rows_the_visual_shows`, five visuals over a
  date table, a fact and a dimension with a blank row: `TOTALYTD`, `SAMEPERIODLASTYEAR` with its
  blank rows dropped, a filter argument replacing a grouping column's filter with ties broken by
  the next column, `IF` inside `SUMX`, a text measure, totals off, a visual filter, a slicer on
  the dimension; seen red with the combinations cap lowered and the new path off), past the cap
  (`an_iterator_bicraft_does_not_stream_takes_the_general_evaluators_values`,
  `a_value_bicraft_cannot_group_exactly_takes_the_general_evaluators_answer`, which pinned the
  refusals before; seen red: "more than 20000 combinations of grouping values to evaluate"), and
  the time budget holds (`an_export_stops_evaluating_its_groups_at_its_time_budget`, seen red
  with both stops removed: "the measures need more work than the preview allows"). Measured on
  2026-12-08 (3 runs, indicative): `export.data.measure_time`, a table of `Ventes[Date]`,
  `Ventes[ClientKey]`, `[Total YTD]` (`TOTALYTD([Total], Ventes[Date])`) and `[Total an passe]`
  (`CALCULATE([Total], SAMEPERIODLASTYEAR(Ventes[Date]))`) to CSV, about one group per fact row,
  1 M rows 1.81 s (311 MB), 10 M rows 1.93 s (1.66 GB, the model's columns), 30,000 rows written;
  before the two cache rules the 1 M-row case took 30.9 s; refused at both sizes before ([benchmarks-log.md](benchmarks-log.md#after-g142-general-evaluator-2026-12-08)).
- **Done (2026-12-08, sixth part).** Past the general evaluator's 20,000 combinations, a measure
  only it computes is also exported:
  - when the grouping columns span several tables whose columns come together in the visual's
    order (its saved sort or its columns' order): each table's combinations are found in its
    order a batch at a time and crossed in the visual's order, and each crossing is evaluated as
    a candidate until the rows are made (`preview::general::first::Walk`);
  - when a grouping column's values tie in its order (a sort-by column with repeated keys, texts
    that differ in case): equal values share a rank (`preview::rank_classes`) and the tied
    combinations keep the general evaluator's order, the one the visual's stable sort keeps:
    each table's combinations in the order of their first row, or of their codes where it lists
    them so (`Engine::combos_by_code`), crossed table by table in the order of the visual's
    fields;
  - when it is sorted by a value the row-by-row evaluator computes, then by the grouping
    columns: that evaluator's rows of the grouping columns and the value alone give every group
    whose value is not blank, in the visual's order, and only the first ones are evaluated in
    full (`preview::general::first::valued`); the groups whose value is blank sort first
    (ascending) or last (descending) and are found by the walk above, skipping the groups that
    have a value. `total_rows` is counted when every group's row is known (descending with
    fewer valued groups than rows wanted, or ascending when the candidates are exactly the
    valued groups), else null.

  A column's distinct values in a group's context (the dates `TOTALYTD` reads for a customer)
  come from one scan of the table grouped by the group's column, kept for the next groups,
  instead of a scan per group; a grouping column's own values in a crossing are the group's
  value when the other filters' rows hold it (`Engine::values_by_group`, export only: a bitmap of
  at most 64 MB, 256 MB kept). The XLSX file is written faster with the same meaning: its sheet text is built in one buffer
  sized up front, plain text copied without the escape loop (`export_data::escape_into`), and
  its parts deflated in 1 MiB pieces on every core (`bicraft_opc::WriteOptions::parallel`: each
  piece ends with a sync flush, the last one finishes the stream, so the bytes are one deflate
  stream and the same on any number of threads). The rows are the full general evaluation's
  (tests `an_export_over_several_tables_the_general_evaluator_computes_writes_the_rows_the_visual_shows`,
  four visuals over a date table, a fact and a dimension;
  `an_export_sorted_by_a_value_the_general_evaluator_computes_writes_the_rows_the_visual_shows`,
  seven visuals sorted by a value either way, blank values, one and two tables;
  `an_export_whose_order_ties_values_writes_the_rows_the_visual_shows`, four visuals over a
  sort-by column with repeated keys and a related table; each compares the export, with the
  combinations cap lowered to 1, with the viewer's rows and count; seen red first with the
  refusal "more than 1 combinations of grouping values to evaluate", and the ties test seen red
  again with every place set to 0), past the cap
  (`an_export_sorted_by_a_value_past_the_grouping_caps_writes_its_first_rows`, 60,000 groups
  either way; seen red first: "more than 20000 combinations of grouping values to evaluate"),
  and the pieces read back whole and give the same bytes on any run
  (`a_part_deflated_in_pieces_reads_back_whole` in `bicraft-opc`, seen red with every piece
  finished: "Invalid checksum"), and the grouped distinct values give the visual's rows
  (`an_export_reading_other_columns_values_in_its_groups_writes_the_rows_the_visual_shows`, a
  70,000-row table, each export cold; seen red with the wrong group's bitmap read and with a
  crossing's value always held). Measured on 2026-12-08 (3 runs, indicative): XLSX of every `Ventes` column
  (150,000 rows written) 1 M rows 0.89 s (1.72 s on 2026-12-03), 10 M rows 2.04 s (2.29 s); the
  iterator visual to XLSX 1 M rows 1.31 s (1.57 s on 2026-12-07), 10 M rows 3.06 s (2.70 s;
  another agent's gate started during these runs); `export.data.measure_time_crossed`
  (`Ventes[Date]`, `Produit[Produit]`, `[Total YTD]`, refused before) 1 M rows 7.44 s, 10 M rows
  14.83 s (27.0 s and 65.6 s before the grouped distinct values);
  `export.data.measure_time_sorted` (`Ventes[ClientKey]`, `[Total]`, `[Total YTD]` sorted by
  `[Total]` descending, refused before) 1 M rows 9.03 s (21.2 s before the grouped distinct
  values), peak 1.91 GB (the cache's 2 GB cap), 10 M rows stopped at its 120 s budget with 5,067
  rows ([benchmarks-log.md](benchmarks-log.md#after-g142-crossings-and-value-sorts-2026-12-08)).
- **Left.** Moved to G159 (an order interleaving tables' columns, a sort by a value the
  row-by-row evaluator cannot compute, measures blank in most groups against the time budget,
  values over several tables sorted by a value past 2,000,000 combinations, a value sort beside
  time intelligence at 10 M rows).
- **Effort.** M.

### G160. A visual's row count with a filter on its column beside time intelligence (2026-12-09, closed 2026-12-09)

- **Status.** Closed 2026-12-09: the viewer gives `dax.evaluate`'s and the export's rows.
- **Seen.** On a 70,000-row fact `Sale(Date, Cust, T, Amount)` of 3,001 customers (G159's test
  data in `crates/engine/src/export_data_tests.rs`), a table visual of `Sale[Cust]` and
  `TOTALYTD(SUM(Sale[Amount]), Sale[Date])` with a visual filter `Cust is not c7` showed
  `total_rows` 3,001; `dax.evaluate` of `COUNTROWS(SUMMARIZECOLUMNS(Sale[Cust], FILTER(ALL(Sale[Cust]),
  Sale[Cust] <> "c7"), …))` and `visual.export_data` gave 3,000. With `[Amt]` beside the year to
  date, or `[Amt]` alone, the viewer counted 3,000 too.
- **Cause.** The extra row was `c7`'s: the viewer had shown the unfiltered data. Cold, the general
  evaluator stopped at its work cap on the filtered visual, the row-by-row evaluator does not
  compute `TOTALYTD`, so the viewer fell back to the visual without its filters (flagged with
  `filters_ignored_reason`). The storage engine's split of a filter context into a base and
  grouping keys (`Engine::aggregate_storage`) made the first filter on a column its key and put
  any later filter on the same column in the base: the visual filter on `Cust` became the key and
  each group's own `Cust` code went to the base, so the grouped `SUM` under each customer's
  year-to-date dates was scanned once per customer (2 × 210 M rows of work against the cap of
  400 M) instead of once for all of them. The export ran after the viewer, on warm caches, and
  stayed under the cap.
- **Answer.** DAX's answer is 3,000: the visual filter removes `c7`, and `SUMMARIZECOLUMNS` drops a
  customer whose measures are all blank (none of the others here).
- **Fixed.** `aggregate_storage` keeps every filter of one column that is a code or a small set of
  codes as one grouping key of the codes they all allow (their intersection; the filters are a
  conjunction, so the split stays exact), so the group's code stays out of the base and one
  grouped scan serves every customer, as without the filter. The test
  `a_visual_filtered_beside_time_intelligence_counts_the_rows_dax_gives` compares the viewer's
  count and rows, the export's rows and `dax.evaluate`'s for `TOTALYTD`, `TOTALQTD`, `[Amt]`, the
  same without the filter, a matrix, and a filter keeping one customer; it failed without the fix
  (the filters not applied).

### G175. The HTML viewer's slicer items for the keyboard and screen readers (2026-12-18, closed 2026-12-18)

- **Found** while closing G173 (the app's slicer items, 2026-12-18): the HTML viewer
  (`bicraft-cli view`, `crates/view/src/page.html`) draws a slicer into the visual's image with
  click regions (`ixHit`), like every visual: the visual itself is a focusable button, but its
  items are not elements, so a screen reader hears neither them nor their checked state and the
  keyboard cannot reach them; only a dropdown slicer's popup lists its items as elements.
- **Status.** Closed 2026-12-18, branch `feat/g175-viewer-scroll-a11y`
  ([desktop.md](desktop.md#interactions)). page.html lays each item of a list, new list, tile
  or button slicer as an element over the drawing: role `checkbox`, or `radio` for single select,
  named after its value, `aria-checked` (`mixed` for a partly selected "Select all"),
  `aria-posinset` / `aria-setsize` among all the items, in a `group` (`radiogroup`) named after
  the slicer. As in the app, Ctrl+Right on the focused slicer enters its items, the arrows (tiles
  in reading order), Home and End move the focus (one item in Tab order, so Tab leaves them), an
  item past the ones shown scrolls the slicer to it, Space or Enter selects as a click does,
  Ctrl+Space adds as Ctrl+click does, the page's polite live region says the new state, and
  Escape gives the focus back to the slicer. The dropdown's popup is a group (radio group) named
  after the slicer of check boxes (radio buttons); Ctrl+Right opens it with its first item
  focused, Escape closes it back to the slicer. In high contrast the server's hit map carries
  each item's label, state and place (`Hit::to_json`, `check`) and the page lays the same items.
  Checked by hand in a headless browser (the repository has no JavaScript test runner); the hit
  map's `check` by `drawn_pages_scroll_from_the_readers_positions` and `hits_become_json_shapes`.
- **Effort.** S–M.

### G166. Right-click menus (2026-12-17, closed 2026-12-18)

- **Done (2026-12-17).** The review of every surface where Power BI Desktop opens a menu on a
  right click, with what BIcraft does there, is the table in
  [desktop.md](desktop.md#right-click-menus-inventory-2026-12-17). Added: a table's or matrix's
  value on the canvas has Copy value and Copy selection (`menus::copy_items`, the text of the
  hit map's cell, the point's fields and values as two tab-separated lines); Shift+F10 on a data
  point focused from the keyboard opens the visual's menu at that point; the Data view's column
  header has a menu (sort, Clear sort, Clear filter, Copy column, Copy table, `column.add`,
  `measure.add`, `column.rename`, `column.remove` on that column) and its cells Copy table; a
  well field's menu has Remove field (`visual.unbind`). Tests: `data_view_tests` (header menu by
  right click and Shift+F10, Copy table, a table's and a matrix's value menu by right click and
  from the keyboard), `filters_ui_tests::the_well_menu_removes_the_field`.
- **Done (2026-12-17, editors' menus).** `crates/ui/src/object_menus.rs` holds the model objects'
  items the Data view and the Model view share, each an engine command: a table's Refresh data
  (`model.refresh`), Edit query (`query.list`: the Power Query editor opens with the table's
  query selected, `pq_editor::open_on`), New measure, New column, Hide or Unhide (`table.set`, at
  once) and Mark as date table (`table.set`'s form, for the date column); a column's Hide or
  Unhide (`column.set`) and New group (`column.group`, the Groups dialog); a relationship's
  Properties (the Edit relationship window). The Data view's header menu adds Hide, New group,
  Refresh data and Edit query; its Data pane's tables add the table items and its column rows get
  a menu; the model diagram adds them to a table's, column's and relationship's menu, the Model
  view's Data pane (and the DAX query view's, the same tree) to a table's and a column's. Power
  Query: a query's menu adds Copy (its M) and Advanced editor; a step's menu adds Edit settings,
  Rename, Delete and Insert step after, on the step right-clicked. Tests:
  `data_view_tests::the_headers_and_the_data_panes_menus_hide_group_and_edit_the_query`,
  `model_explorer_ui_tests::the_diagrams_and_the_explorers_menus_mark_open_and_hide`,
  `pq_editor_ui_tests::the_queries_and_the_steps_menus_copy_edit_rename_insert_and_delete`.
- **Done (2026-12-17, branch `feat/g166-report-menus`).** Include and Exclude on a data point
  (a chart's mark, a table's or matrix's value): new commands `visual.include` and
  `visual.exclude {page, visual, points?, point?}` (`crates/engine/src/point_filter.rs`) add one
  visual-level filter card of type `Include` or `Exclude`, an `In` over the point's grouping
  columns (a point of several fields goes as a whole; a second exclusion adds a card and keeps
  the first). The card's `type` and `howCreated` come from the public schema; the condition's
  shape is *inferred*, not compared with a file Desktop saved (docs/formats/pbir.md, "Include and
  Exclude"). The Selection pane's rows have a menu (Group, Ungroup, Hide or Show), the Bookmarks
  pane's rows one (Update, Rename, Delete, Group, Ungroup), a well field's menu Move up and Move
  down (`visual.move_field`); each by right click and Shift+F10. Tests:
  `preview_filters_tests::include_and_exclude_filter_the_point_of_several_fields` (engine),
  `data_view_tests::include_and_exclude_filter_the_point_right_clicked`,
  `selection_ui_tests::the_selection_pane_rows_have_a_menu`,
  `bookmarks_ui_tests::the_bookmarks_pane_rows_have_a_menu`,
  `filters_ui_tests::the_well_menu_moves_the_field_up_and_down`.
- **Done (2026-12-18, branch `feat/g166-menus-rest`).** The Report view's Data pane: a column's
  or measure's Add to filters puts an empty filter card on the selected visual (`visual.filter`,
  greyed while none is selected), and for a column on the page shown (`page.filter`) or every
  page (`report.filter`), which take columns only; a column's Add to drillthrough adds it to the
  page shown, which becomes a drillthrough page, or to another drillthrough page (`page.set_type`
  with the page's drillthrough fields and the column; greyed on a page that drills through on it
  already). A table's menu adds Edit query (the Power Query editor on its query, not on a
  calculated table), Unhide all (its hidden columns and measures, one `column.set` or
  `measure.set` each, so one undo step each) and the pane's Expand all and Collapse all (view
  state). A well field's menu adds Conditional formatting on a table's or matrix's value
  (Background color, Font color, Data bars, Icons, Web URL: the Build pane shows its Format visual
  tab and the dialog opens on that series once the visual's formatting is read,
  `conditional_dialog::open_from_well`), greyed on other visuals with the reason, and New quick
  measure (the dialog with the field as its base). Tests:
  `panes_ui_tests::the_data_pane_adds_a_field_to_filters_and_to_drillthrough`,
  `panes_ui_tests::the_data_pane_table_menu_unhides_all_folds_the_tree_and_edits_the_query`,
  `panes_ui_tests::the_well_menu_opens_conditional_formatting_and_a_quick_measure`.
- **Done (2026-12-18, branch `feat/g166-include-exclude-desktop`).** Include and Exclude
  checked against Power BI Desktop 2.161.851.0 (Store, French UI) on our synthetic report (a
  column chart, a chart with a legend, a table and a matrix; one and two fields, Ctrl+click,
  repeated, mixed), recorded in `crates/engine/tests/desktop/include_exclude.json`
  (docs/formats/pbir.md "Include and Exclude"). The new card's shape was already Desktop's (no
  `field`, `In` over the point's columns, `Not` to exclude); what changed: a visual keeps one
  card of each type, a second exclusion joins the Exclude card (further rows of its `In`, or
  `Or` with an `In` of other columns) and an inclusion rewrites the Include card's points
  (`point_filter.rs`). The snapshot lists these cards as `kind: points`, `type: include |
  exclude` with their points (`point_filter::card_points`), and the Filters pane shows them as
  Desktop does ("Excluded (2)", the points listed read-only, Remove, Lock and Hide by the card's
  name: `visual.filter {card, …}`, `visual.clear_filters {card}`). Tests:
  `include_exclude_tests` (engine: the cards written equal Desktop's at each of 15 steps; the
  cards Desktop saved read back and filter the points it drew; a card by its name),
  `filters_ui_tests::include_and_exclude_cards_list_their_points_and_go_by_their_name`.
- **Done (2026-12-18, branch `feat/g166-menus-last`).** Power Query: a step's menu has Move up
  and Move down, new command `query.move_step {…, step, to: up | down | place}`
  (`bicraft_data::m::steps::move_step`: where the moved step reads the step it passes, the chain
  follows, as Desktop's editor rewires it; refused, naming the steps, when a step would go before
  the step it reads; `query.steps` gives each step's `move_up` and `move_down`, which grey the
  items), and Delete until end, one `query.remove_step {until_end: true}` (the step and every
  step after it; refused on the first step and while a step kept reads one removed). Properties
  on a table, column or measure in the Report view's Data pane, the Data view (its header and its
  Data pane) and the Model view (the diagram and its Data pane, also the DAX query view's): the
  Model view with the object selected alone and its Properties pane on it
  (`object_menus::Extra::Properties`, view state). Unhide all on a table in the Data view (its
  header, its Data pane) and the Model view (the diagram, its Data pane): one `column.set` or
  `measure.set` per hidden column and measure, as the Report view's Data pane sends them. Tests:
  `bicraft_data` `tests_steps::move_a_step_and_the_chain_follows`,
  `delete_until_end_keeps_the_steps_before`; engine
  `query_steps_tests::move_steps_and_delete_until_end`; UI
  `pq_editor_ui_tests::the_steps_menu_moves_a_step_and_deletes_until_end`,
  `panes_ui_tests::the_data_pane_properties_show_the_object_in_the_model_view`,
  `data_view_tests::the_data_views_menus_unhide_all_and_show_the_properties`,
  `model_explorer_ui_tests::the_model_views_menus_unhide_all_and_show_the_properties`.
- **Done (2026-12-18, branch `feat/g75-group-data-desktop`).** Include and Exclude's inferred
  cases checked in Desktop 2.161.851.0 on a report of two related tables, recorded in
  `crates/engine/tests/desktop/group_data.json` (docs/formats/pbir.md "Include and Exclude"): a
  point of two tables (a `From` entry per table, in the `In`'s column order), whole number,
  decimal, date and true/false literals, a point holding a `GroupRef` group, an Include over other
  columns (the card rewritten) were already what BIcraft writes; Desktop keeps no matrix selection
  mixing a row header and a value (Ctrl+click on the other kind selects it alone), which
  `view.interact` now does for a point of other columns than the selection's. Test:
  `group_data_tests::group_data_include_and_exclude_write_what_desktop_wrote`.
- **Done (2026-12-18, branch `feat/g166-menus-close`).** Power Query: a step's Extract previous,
  new command `query.extract_previous {…, step, new_name?, names?}`
  (`bicraft_data::m::steps::extract_previous`: the steps before the step become a new query, its
  result the step just before; the query starts with `Source = <new query>`, the steps after kept
  as written; refused on the first step and when a step kept reads an extracted step other than
  the one just before), the new query added not loaded. A query's Create function, new command
  `query.create_function` (a function query `(P as text, …) => <M>` whose parameters are the
  parameters the query reads, the editor's drafts first, typed from their `Type`; `() => …` when
  it reads none; added not loaded; Desktop also links the query to the function, BIcraft does
  not), and Convert to parameter and Convert to query, new command `query.convert_parameter {…,
  to}` (`bicraft_data::m::sources::to_parameter`, `to_query`: a query whose value is one literal
  becomes `value meta [IsParameterQuery=true, Type=…, IsParameterQueryRequired=true]`, and back;
  greyed with the reason while the query loads, as a parameter is not loaded). The Data view's
  Data pane: a column's New quick measure (the dialog, the column as base), Rename and Delete
  from model (their forms); the Model view: a measure's Hide or Unhide (`measure.set`) on the
  diagram and in its Data pane. Tests: `bicraft_data`
  `tests_steps::extract_previous_starts_the_query_from_the_new_one`,
  `tests_sources::a_literal_query_converts_to_a_parameter_and_back`; engine
  `query_steps_tests::extract_previous_convert_to_parameter_and_create_function`; UI
  `pq_editor_ui_tests::the_menus_extract_previous_convert_to_parameter_and_create_function`,
  `data_view_tests::the_data_panes_column_menu_has_quick_measure_rename_and_delete`,
  `model_explorer_ui_tests::the_model_views_menus_hide_a_measure`.
- **Done (2026-12-18, branch `feat/g166-menus-final`).** Power Query: the queries list's Move
  up and Move down, new command `query.move {name, to: up | down | place}`
  (`query_groups::query_move`: a query moves among its group's queries, the queries in no group
  among themselves, and the model's `PBI_QueryOrder` annotation keeps the order, added when the
  model has none; `mquery::query_order`, `write_query_order`); `query.list` gives the queries in
  that order and each one's `description`; the editor holds the moves until Close & Apply, which
  writes the list's order (`query.apply {order}`), the items greyed at the group's ends. A
  query's Properties: one panel with its name (the window's rename, `query.rename`), description
  (`query.apply {descriptions}`, as `table.set` and `expression.set`), Enable load and Include
  in report refresh (the window's `loads` and `includes`). A step's Properties: its name and
  description, kept as `//` lines right above the step in the query's `let`
  (`bicraft_data::m::steps::set_description`, `Step::description`; a step moved takes its
  description along; docs/formats/model-objects.md), written by `query.edit_step
  {description}`, shown as the step's tooltip. Paste: Ctrl+V with the queries list focused
  makes a query of the text pasted (`query.new {kind: blank, expression}`, checked as M); the
  menu's Paste reads the clipboard where the shell can (`Shell::read_clipboard`), and is greyed
  elsewhere with how to paste. The Report view's Data pane: a display folder's Rename (a name
  field in the tree, Enter renames, Escape cancels; its objects and subfolders follow), Delete
  folder (its objects and subfolders move up to where it was, none deleted) and Unhide all
  (its hidden objects), one `column.set`, `measure.set` or `hierarchy.set` per object. Each
  opens by right click and Shift+F10, in English and French. Tests: `bicraft_data`
  `tests_steps::a_steps_description_is_the_comment_lines_above_it`; engine
  `query_steps_tests::queries_move_in_their_group_and_keep_their_descriptions`; UI
  `pq_editor_ui_tests::the_queries_menu_moves_pastes_and_shows_properties`,
  `panes_ui_tests::the_data_pane_folder_menu_renames_unhides_and_deletes_the_folder`.
- **Closed (2026-12-18).** Every surface of the inventory has its menu; the smaller items still
  missing went to [G190](../gaps-open.md#g190-right-click-menus-the-smaller-items-left-2026-12-18).
- **Effort.** M.

### G188. Group members' positions are relative to their group in PBIR (2026-12-18, closed 2026-12-18)

- **Status.** Seen in Power BI Desktop 2.161.851.0 (Store) on 2026-12-18 during G48's check:
  Format › Group on a card and a chart both at page position (40, 40) saved a group at (40, 40)
  and each member at **(0, 0)**, its position relative to the group, in `visual.json`. The
  other way round, a project where `visual.group` (BIcraft) grouped a slicer at (40, 40) and a
  card at (320, 40), writing the group at (40, 40) and the members at their page positions, opened
  in Desktop with the slicer drawn at (80, 80) and the card at (360, 80): Desktop adds the group's
  position. The Desktop-written fixture
  `crates/engine/tests/fixtures/layout-oracle/groups/desktop` agrees (a nested group at (20, 30)
  inside one at (100, 50), its members at (10, 10)), and so does its legacy layout. Raised to P1
  on 2026-12-18: files BIcraft wrote opened in Desktop with grouped visuals out of place.
- **Fixed on 2026-12-18** (branch `fix/g188-group-relative-positions`). The report model keeps
  page positions and the conversion happens at the file boundary, in the new
  `bicraft_report::groups` ([pbir.md](../formats/pbir.md#visual-groups)): the readers add the
  positions of a visual's groups (`positions_to_page`), the writers save its page position less
  its parent group's (`file_xy`), and a visual that did not move is saved with the numbers read
  (`Page.read_positions`, for sums that floating point cannot undo), so Desktop's files round-trip.
  Audit:

  | Where | Positions | Change |
  |---|---|---|
  | PBIR reader (`crates/pbir/src/read.rs`, `read_page`) | `visual.json` `position`, relative to `parentGroupName` | adds the groups' positions |
  | PBIR writer (`crates/pbir/src/write.rs`, `visual_json`) | the same | subtracts the parent group's position |
  | Legacy layout reader (`crates/layout-bb/src/read.rs`, `read_page`) | container `x`, `y` and `layouts[id 0].position`, relative to `config.parentGroupName` | adds the groups' positions |
  | Legacy layout writer (`crates/layout-bb/src/write.rs`, `visual_to_legacy`) | the same | subtracts the parent group's position |
  | Legacy → PBIR flattening (`crates/layout-bb/src/convert.rs`, `flatten_groups`) | members placed at their page positions | no longer adds the groups' positions (the reader did) |
  | TMDL, TMSL, PBIP, PBIX containers | none of their own (they carry PBIR or the legacy layout) | none |
  | Engine commands (`visual.group`, `ungroup`, `move`, `align`, `paste`, `duplicate`, `remove`, `report.apply`, import), snapshot, renderer, canvas and hit-testing | page positions | none: they were right once the files are converted |
  | Phone layout (`mobile.json`, legacy layout id 1) and bookmarks | kept as read | not checked (Left) |

  Tests: `groups::tests` (nested groups, missing parents and loops, chains past the depth cap
  of 64, sums that round),
  `group_members_are_page_positions_in_memory_and_relative_in_files` and
  `a_new_group_saves_its_members_relative_to_it_as_desktop_does` (`crates/pbir/tests/fixture.rs`),
  `group_members_are_read_at_page_positions_and_written_relative_to_their_group`
  (`crates/layout-bb/tests/layout.rs`), `desktops_group_members_open_at_their_page_positions`
  (`crates/engine/tests/layout_oracle.rs`, Desktop's nested groups in PBIR and in the legacy
  layout, and PBIR saved back with Desktop's numbers) and
  `groups_are_saved_with_their_members_relative_to_them` (`canvas_edit_tests.rs`: `visual.group`
  twice, a PBIP save, a move of the outer group and two ungroups).
- **Checked in Desktop and closed on 2026-12-18** (branch `feat/g29-interactions-desktop`). Power
  BI Desktop 2.161.851.0 (Store) opened a report whose page held a group inside a group, made by
  `visual.group` and saved by BIcraft as a PBIX and as a PBIP: every container was drawn at
  BIcraft's page positions, and Desktop saved the members back relative to their group,
  unchanged. On the phone layout, members of two groups at different places were drawn at their
  own `mobile.json` positions, no group position added, and the phone layout's visuals pane
  listed visuals only, never a group (as `visual.mobile` refuses a group); a bookmark Desktop
  added on that page held no position. So BIcraft's reading of `mobile.json` and bookmarks as
  they are is right, and nothing is left. Recorded in
  `crates/engine/tests/desktop/interactions_g29.json` (`groups`), replayed by
  `group_members_are_where_desktop_drew_and_saved_them` (`interact_g29_desktop_tests.rs`);
  [interaction-oracle.md](../dev/interaction-oracle.md#selections-over-several-tables-points-without-data-bookmarks-groups).
- **Where.** `crates/report/src/groups.rs`, `crates/pbir/src/`, `crates/layout-bb/src/`.
- **Effort.** S.

### G202. The desktop app's screenshot tests had gone stale (2026-12-19, closed 2026-12-19)

- **Status.** The desktop app's screenshot tests compile only with `--features gpu-tests`
  (`egui_kittest/wgpu`), which neither `cargo xtask ci` nor `cargo xtask heavy` ran, so nobody
  had run them for weeks. On private main (2026-12-18, Windows, a wgpu adapter present)
  `cargo nextest run -p bicraft-desktop --features gpu-tests --no-fail-fast` ran 133 tests:
  117 passed, 16 failed. Each failure was a test left behind by an intended change of the app;
  none was a regression of the app:

  | Tests | Cause | Changed by | Fix |
  |---|---|---|---|
  | 11 that open the Model view (`modelsec_shots::open` for the dataview, daxq, keyboard, rels, roles, storage (2), tmdl and modelsec (autodetect, perspectives) screenshots; `view_as_shots`) | they clicked the ribbon's "Model" tab, renamed Modeling (Modélisation), which no longer switches to the Model view | b967a980 (2026-12-02, the view rail) | click the Modeling tab, then the view rail's Model view, which keeps it; `open` clicks the rail only after the Modeling tab, so `visual_project_shots` keeps its Insert tab in the Report view |
  | `view_as_shots` (once the tab was found) | View as, the Modeling ribbon's last group, lies past the 1400-point window's right edge, so the click missed and the dialog did not open | the Modeling tab's groups (b967a980 and later) | scroll the button into view first, as `view_as_ui_tests` does, and check that the dialog opened |
  | `optimize_shots` | the test opened the Analyze tab; Pause visuals is on the Optimize tab | 12d4fc42 (2026-11-27, G60) | open the Optimize tab |
  | `control::tests::an_agent_drives_the_desktop_app_through_the_socket` | without `.wgpu()` the test expected no frame; with egui_kittest's `wgpu` feature its default renderer is wgpu too, so the screenshot succeeds | 8bbc9615 (2026-11-05, written so) | the expectation follows the build: no frame without `gpu-tests`, the PNG checked with it |
  | `shots::data_view_screenshots` ("the records") | `data_view::point_at` returns the point, the points of a mark and the measure; the test sent the whole tuple as `point`, which `visual.records` refused | 19ae853f (2026-11-24, G109) | send them as the visual's right-click menu does |
  | `drill_shots::drill_screenshots` ("the interaction's answer") | a plain click on the drillthrough page's Back button does nothing while editing: buttons act on Ctrl+click there | 42f8214b (2026-11-06, M11.20) | Ctrl+click, as `drill_ui_tests` does |
  | `pq_shots::power_query_editor_screenshots` ("the merge") | the French window names the merge step "Requêtes fusionnées"; the test waited for "Merged Queries" | 3bf832f2 (2026-12-02, G67) | wait for the step name of the window's language |

- **Now.** All 134 tests pass (the 133 and the adapter probe), and `cargo xtask heavy` runs them
  after its heavy tests and long runs ([ci.md](ci.md#the-nightly-path)): it builds them, runs
  `tests::gpu_adapter_probe` alone, and when wgpu finds no adapter prints `gpu-shots: skipped,
  no GPU adapter` and says the step was skipped in its closing line. They run eight at a time
  (the `wgpu` test group of `.config/nextest.toml`, for runs by hand too): at nextest's default
  twenty, `bookmark_slicer_screenshots` and `synced_slicer_screenshots` timed out waiting for
  wgpu's frame (10 s, egui_kittest's limit) in three runs out of three, and passed alone. Eight at a
  time took 236 s for the 134 tests, and the whole step 4 min 12 s once built (measured, Windows,
  2026-12-19), more than the gate's budget allows, so the step is in `heavy`, not `ci`. With
  `WGPU_BACKEND=metal` (no adapter on Windows) the step printed its note and was reported
  skipped.
- **Where.** `apps/bicraft-desktop/src/tests/` (the tests above, `tests.rs`
  `gpu_adapter_probe`), `xtask/src/ci.rs` (`gpu_shots`), `.config/nextest.toml`.
- **Effort.** S.

### G204. RELATED does not follow a relationship USERELATIONSHIP activates (2026-12-20, closed 2026-12-20)

Found while folding G10's DirectQuery passes. Over the rows, BIcraft's `RELATED` walks the
model's active relationships only (`preview_eval.rs`, `related_value` over `expanded`), so in
`CALCULATE(SUMX(Sales, Sales[AMOUNT] * RELATED(Code[SEG])), USERELATIONSHIP(Sales[QTY],
Code[CAT]))` it reads Code through the active `Sales[GRP]` relationship. DAX's `RELATED` follows
the relationship active in its evaluation context, the one `USERELATIONSHIP` activates there
(not yet checked against Microsoft's engine).

- **Effect.** Import and DirectQuery rows give such measures the values of the active
  relationship. DirectQuery groups (G10) join a dimension `RELATED` reads directly on the
  activated relationship, as DAX does, so the two paths of BIcraft can disagree; a `RELATED`
  through middle tables in such a pass keeps the rows for that reason.
- **Fix.** Let `RELATED` (and `RELATEDTABLE`) take the relationships the filter context
  activates, check the values against the engine oracle, then fold the middle-table case in
  `preview_dq_agg.rs` (`grouped`, the `RELATED` chain's guard).
- **Checked against the engine and closed on 2026-12-20** (branch
  `fix/g204-related-userelationship`). 161 queries on a synthetic model
  (`crates/engine/tests/dax_related_active`), answered by the engine of Power BI Desktop
  2.161.851.0 (Store), showed more than `RELATED` alone: `RELATED` and the iterators' fast paths
  follow the relationships `USERELATIONSHIP` activates and `CROSSFILTER(…, NONE)` cuts (now
  `expanded_in`, `related_value`, `row_deps`); a row context of the column's own table is
  skipped; a table filter or a context transition keeps the expanded table's rows it was made
  with, so under another relationship a row stays only while it reaches the same related row
  (`FKind::Link`); `CROSSFILTER(…, NONE)` nested in a `CALCULATE` that activated the
  relationship cancels the activation; `USERELATIONSHIP` beside `CROSSFILTER(…, NONE)` of the
  same relationship, and two `USERELATIONSHIP` of relationships following each other that each
  replace an active one, are refused in one `CALCULATE` (`check_rel_args`); a snowflake's blank
  row reaches the next table (`propagate_codes`, `own_blank_row`). `RELATEDTABLE` already
  followed its context. 87 of the 161 agreed before, 160 now; the one left is G205 (a
  variable's type). The middle-table case of G10 is folded: a `RELATED` through middle tables in
  a pass activating a relationship joins its first step on that relationship
  (`preview_dq_agg.rs`, `related_through_middle_in_pass` over the five fake servers). Rules in
  [formats/dax-functions.md](../formats/dax-functions.md#related-relatedtable-and-the-relationships-a-calculate-changes-g204),
  figures in [dax-oracle.md](dax-oracle.md#relationships-a-calculate-changes-testsdax_related_active-g204-2026-12-20).
- **Where.** `crates/engine/src/preview_eval.rs`, `crates/engine/src/preview_eval_storage.rs`,
  `crates/engine/src/preview_dq_agg.rs`.
- **Effort.** S.

### G205. A variable holding a whole number is typed as a decimal number (2026-12-20, closed 2026-12-21)

Found while recording G204's corpus (`crates/engine/tests/dax_related_active`, query
`rd-related-in-var-in-calc`). In a DAX query, `CALCULATE(VAR x = 1 RETURN x + COUNTROWS(Dim))` is
a whole number for Microsoft's engine (Power BI Desktop 2.161.851.0: the result column is
`int64`); BIcraft types it as a decimal number (`double`), as it does `VAR x = 1 RETURN x`, while
it gives `1 + COUNTROWS(Dim)` without the variable as `int64`. The values agree.

- **Effect.** A query's result column, and what a client reads of its type, differs from the
  engine's when a whole number goes through a variable.
- **Fix.** Give a variable the type of its expression where the result's type is inferred,
  check against the engine oracle (the G204 corpus lists the query as a known difference).
- **Where.** `crates/engine/src/dax_query.rs`, `crates/engine/src/preview_eval.rs` (result types).
- **Effort.** S.
- **Done (2026-12-21).** Where a result's type is told without evaluating it
  (`Engine::static_type`), a variable now has the type of its expression: `VAR … RETURN` binds
  each variable's scalar type beside the columns of the table it holds (`bind_types`, the
  scope `type_tables`), a query's `DEFINE VAR` too (`dax_query.rs`), and a variable read in the
  body (`Expr::Name`) gives that type. So `VAR x = 1 RETURN x` and the G204 query are `int64`,
  as the engine gave, and a logical variable in arithmetic (`VAR b = TRUE() RETURN b + 1`) is
  `int64` as `TRUE() + 1` is (it was `double`); a Currency or a date read through a variable
  kept their types already, from the values. A user-defined function's `val` arguments, bound
  as variables, keep their types too (`user_defined_functions_are_evaluated` now gives `6` for
  `Twice(3)`, BIcraft's own expectation before; type hints are not compared with Desktop). Tests: the G204 corpus replay with no known
  difference left (`related_active_oracle_matches_the_engine`), and
  `variables_keep_their_expressions_type` (a whole number, a logical, a Currency, a date, through
  `VAR`, a chain of `VAR`s and `DEFINE VAR`, each against the same expression written in place),
  both seen failing without the change.
### G209. Model and report checks left (2026-12-21, closed 2026-12-21)

`model.analyze` runs the best-practice rules and BIcraft's report rules (broken fields, stale
`queryRef`s and selectors, dangling interactions), `relationship.add` refuses an ambiguous or
duplicate path, and `validate-*` check DAX, models and reports. What a model or report opened
from a file can still hold without a finding:

- **Want.**
  - Model: an ambiguous filter path made by active relationships; two active relationships
    between the same tables; a sort-by-column cycle or self reference; a sort column with more
    than one value for a value of the column it sorts, in loaded data (the refresh error Desktop
    gives); relationship key columns of different data types; a measure with both a static and a
    dynamic format string; a visible measure in a hidden table.
  - Report: duplicate page or visual names; a visual outside its page or of zero size.
  - Power Query: a query naming a step, parameter or query that does not exist.
  - Audit first which of these the existing checks already find, and list the result as a table
    in `docs/dev/mcp.md`; add the others as rules with their severity, location and, where one
    command repairs it, a `fix`.
  - The app: a Problems pane that re-runs the checks after each edit (debounced, in the
    background), each finding selecting its object on a click, its count in the status bar.
- **Where.** `crates/engine/src/analyze.rs`, `report_lint.rs`, `report_checks.rs`, `crates/ui`.
- **Effort.** M.
- **Status.** Closed 2026-12-21 on branch `feat/g209-model-checks`. The audit is the table in
  [mcp.md](mcp.md#best-practice-analysis) ("Model, Power Query and layout rules"): of the
  checks wanted, `report.validate` found duplicate page names (not display names), duplicate
  visual names and visuals off their page or of no size, `model.validate` the M names that do not
  exist, the default best-practice rule `RELATIONSHIP_COLUMNS_SAME_DATA_TYPE` key columns of
  different types; the editing commands refused the rest, which nothing found on an opened model.
  `crates/engine/src/model_lint.rs` adds them to `model.analyze` as twelve rules (`MODEL_*`,
  `M_UNDEFINED_NAME`, `REPORT_DUPLICATE_*`, `REPORT_VISUAL_*`) in the report rules' finding shape,
  with a `fix` where one command repairs it (`relationship.set`, `column.set`, `measure.set`,
  `page.rename`, `visual.set_position`); `model_rules: false` (CLI `--no-model-rules`) leaves the
  model ones out. The sort-by check reads the session's data (columns up to 1,000,000 rows) and
  describes BIcraft's rule, the refusal `column.set` makes, not Desktop's refresh. The app's
  Problems pane (`crates/ui/src/problems_pane.rs`, [desktop.md](desktop.md#problems-pane-g209-2026-12-21))
  runs `model.analyze` on the document's source 0.8 s after the last edit while it is open,
  lists the findings errors first, selects a finding's object on a click, and puts the counts in
  the status bar. Tests: `crates/engine/tests/model/model_lint_tests.rs` (10),
  `crates/ui/src/tests/problems_ui_tests.rs` (3).

### G207. A language server for DAX, M and TMDL files (2026-12-21, closed 2026-12-21)

People and coding agents who edit a PBIP project's files as text (TMDL, DAX in measures, M in
partitions and expressions) get no check until the project is opened, while BIcraft already
checks the same text in its formula bar, its Advanced editor and its TMDL view.

- **Want.** `bicraft-cli lsp`: a Language Server Protocol server over stdio for `.tmdl`, `.dax`
  and `.m`/`.pq` files, the model read from the PBIP project around the file (or a `--model`
  path): diagnostics with their ranges as the files change, completion (tables, columns,
  measures, functions, M library names and steps), hover and signature help, go to definition
  across the project's files, and formatting where BIcraft formats. It reuses the checks that
  exist (the DAX binder, `m.complete`, `m.hover`, `m.signature`, `tmdl.check`), so the editor
  and the app say the same things. Confined to the files the editor opens and the project
  folder; hostile input never panics.
- **Why.** An agent that edits the text learns of an unknown measure or a broken reference at
  the next turn instead of when Desktop refuses the project.
- **Where.** `apps/bicraft-cli`, a protocol module or crate at L6 beside `mcp`
  (`xtask/src/layers.rs`); `docs/dev/lsp.md` for setup in common editors.
- **Effort.** M.
- **Done (2026-12-21).** `bicraft-cli lsp [--model PATH]` runs the new crate `crates/lsp`
  (`bicraft-lsp`, L6): the protocol over stdio with `Content-Length` framing (`frame.rs`: header
  lines capped at 8 KiB, bodies at 64 MiB, a message without a usable length skipped), the
  lifecycle, full and incremental document sync, and for `.tmdl`, `.dax` and `.m`/`.pq` files:
  diagnostics with exact ranges in UTF-16 units (`tmdl.check` on a TMDL file read as a script of
  its objects, which now also gives where each DAX diagnostic ends, `end_line`/`end_column`;
  `dax.validate_query` or `dax.validate`; `m.validate`), completion (the formula bar's DAX
  suggestions, `m.complete`), hover (a DAX function's signature and description, a table, a
  column's type, a measure's expression; `m.hover`), signature help (`m.signature` and the
  formula bar's), go to definition of a table, column or measure to its TMDL line across files,
  and formatting by `dax.format` and `m.format` (TMDL: an error saying there is none). The
  model is the `*.SemanticModel` folder around the file (or `--model`, or the project found
  walking up inside the workspace folders), read from its `definition/` files with the open TMDL
  buffers in place (`bicraft_tmdl::read_folder_documents`), so an unsaved measure is seen by the
  `.dax` files at once. To share the formula bar's completion and signature help, its DAX text
  services moved unchanged from `crates/ui/src/dax_text.rs` to the new L0 crate `bicraft-daxlang`
  (the UI re-exports it as `dax_text`). Tests: `crates/lsp/tests/it/main.rs` (a session over
  in-memory streams: an unknown column's range in a TMDL measure, cleared by the fix; an
  unsaved TMDL measure seen by a `.dax` file; definition, completion after `Sales[`, hover,
  signature help, formatting; `model.tmdl` and `database.tmdl` reported clean; UTF-16
  positions; malformed headers and bodies answered or dropped), each seen failing without its
  change, and `crates/lsp/tests/fuzz_smoke.rs` (mutated sessions). What was left was G214.

### G208. `batch` steps reading earlier results (2026-12-21, closed 2026-12-21)

`batch` (MCP, and the CLI's batch input) runs its steps in order, but a step cannot use what an
earlier step answered: a visual added by step 1 cannot be bound by step 2 in the same batch
without its name being known in advance.

- **Want.** A parameter value that refers to an earlier step's result (by index or by a step
  name, then a path into its answer) is replaced before that step runs; a reference to a
  missing step or field refuses the batch before anything runs, naming the step and the path.
  Documented in `docs/dev/mcp.md` with an example.
- **Where.** `crates/mcp/src/tools.rs` (`batch`), `Session::batch_atomic`, the CLI's batch.
- **Effort.** S.
- **Done (2026-12-21).** A parameter value that is an object whose only key is `$ref`, with
  `STEP.PATH` (the step's index from 0 or its `name`, then a dotted path into its result), is
  replaced by that value just before the step runs (`crates/engine/src/batch_refs.rs`:
  `check`, `Session::batch_with_refs`, over `batch_atomic_with`). References to a missing step,
  to the step itself or a later one, a name no step has, or a bad step name refuse the batch
  before anything runs, naming the step and the reference; a path the earlier result lacks fails
  that step, so an atomic batch rolls back as one. MCP `batch` and `bicraft-cli run` (`--file`
  steps take `name`) both use it; why an object and not a string is in
  [mcp.md](mcp.md#steps-that-use-earlier-results). Tests: `batch_steps_use_earlier_results`
  (bicraft-mcp: a visual added then bound and moved by index and by name; a forward reference,
  an unknown name and a missing step refuse with the session unchanged; a missing path rolls
  back) and `run_steps_use_earlier_results` (bicraft-cli).

### G210. Paginated report outline (2026-12-21, closed 2026-12-21)

Paginated report files (`.rdl`, Report Definition Language, an XML format with a public
specification, [MS-RDL]) are not read: a user asking whether BIcraft handles them gets "no".

- **Want.** Open an `.rdl` file read-only and give its outline through a command, the CLI and
  the app: data sources (kind and connection without secrets), datasets with their query text
  and fields, report parameters with their types and defaults, and the report items (tablix,
  charts, text boxes) with the fields they use. No rendering. The XML is hostile input: bounded
  size and depth, a fuzz smoke test.
- **Where.** A reader module or crate at the formats' layer, a command in `engine`.
- **Effort.** S–M.
- **Done (2026-12-21).** A new crate at the formats' layer, `bicraft-rdl` (L3,
  `crates/rdl`), reads an `.rdl` file of any namespace from 2005 to 2016 (`outline`): data
  sources (embedded or shared, data extension, connection string with password, key, token and
  secret values masked by `mask_secrets`, integrated security), datasets (data source, command
  type and text, query parameters, fields with their data field, calculated value and recorded
  type), report parameters (type, prompt, flags, defaults and allowed values written in the file
  or read from a dataset) and report items (tablix, chart, text box, image, subreport, rectangle,
  map, gauge, the 2005 data regions; body, page header or footer; their container, dataset and
  the `Fields!` names their expressions use). Input is capped at 32 MiB, 2,000,000 nodes and
  256 levels; DTDs are refused, so no entity is expanded. The command `rdl.outline {path}`
  (read only, its path confined in server mode, shared runs, a palette entry), the CLI
  `bicraft-cli rdl PATH`; the format note is [formats/rdl.md](../formats/rdl.md), the fixtures are
  hand-written from [MS-RDL] (`crates/rdl/tests/fixtures/SOURCE.txt`). Tests: the outline of both
  fixtures, secret masking, hostile input (a DTD with an external entity, nesting past the cap,
  another root, bytes that are not text, UTF-16), a fuzz smoke test (`crates/rdl/tests/fuzz_smoke.rs`),
  the CLI's `rdl_outlines_a_paginated_report`, and the command in the roles, sandbox and hostile
  parameter tests.

### G211. A scored summary by area (2026-12-21, closed 2026-12-21)

`docs/gaps.md` lists every shortfall one line at a time; a reader cannot see at a glance how far
BIcraft goes against Power BI Desktop in each area (files, modeling, DAX, Power Query, report
authoring, visuals, connectors, server).

- **Want.** A table by area with a score from 0 to 5 and one line on what is missing, each score
  tied to the gaps and parity checklist rows it rests on, linked from the README; `cargo xtask
  plan-check` fails when a gap of an area opens or closes without the table being reviewed. No
  Desktop performance figures (§1).
- **Where.** `docs/`, `xtask/src` (plan-check).
- **Effort.** S.
- **Done (2026-12-21).** [standing.md](../standing.md) scores ten areas (file formats, modeling,
  DAX, Power Query, report authoring, visuals, interactions, connectors and DirectQuery, server
  and embedding, automation and agents) from 0 to 5 under a scoring rule written above the
  table, with one line on what is missing, the open gaps each score rests on and the crates each
  area covers; linked from the README. `cargo xtask plan-check` (`check_standing`) fails when a
  row cites a gap that is not open, when a score is outside 0 to 5, and when an open gap names a
  crate a row lists without that row citing it (`engine` and `ui` serve every area and are listed
  by no row). Test: `the_standing_table_follows_the_open_gaps`. No performance comparison.

### G220. Merging PBIP branches by object (2026-12-21, closed 2026-12-21)

Teams that keep a PBIP project in git report merge conflicts when two branches change different
objects of the same file (two measures added to one table, a visual moved on one branch and
retitled on the other), and when a save only changes the order of objects (raised in public user
forums, 2026-12-21). `bicraft-cli diff` and `file.textconv` compare by object; nothing merges by
object.

- **Want.** A three-way merge by object for `.tmdl` files, `model.bim` and PBIR JSON files: a
  command, `bicraft-cli merge`, and a git merge-driver form; a property changed on one side takes
  that side; both sides to different values is a conflict, reported by object and property; a
  rename recognised by `lineageTag` follows the object; order changes alone are not changes;
  ours' order and text kept for everything unchanged. The setup lines for git in `docs/dev/diff.md`.
- **Where.** `crates/diff`, `crates/tmdl`, `crates/tmsl`, `crates/pbir`, `crates/engine`,
  `apps/bicraft-cli`.
- **Effort.** M.
- **Done (2026-12-21).** `file.merge {base, ours, theirs, path?, out?, report?}` (read-only
  without `out` and `report`; a palette entry), `bicraft-cli merge BASE OURS THEIRS [-o OUT]
  [--report FILE] [--path NAME]` and `bicraft-cli merge-driver %O %A %B %P`, which writes into
  `%A`, exits 0 clean and 1 on conflicts, and merges a file it cannot merge by object line by
  line with `git merge-file`. TMDL merges in `crates/tmdl/src/merge.rs`: each version's entries
  keep their lines (description, header and expression, blank lines after), are matched by kind
  and name then by a unique `lineageTag`, and merge value by value (expression, description,
  name, properties); the result is assembled from ours' lines, theirs' changed entries and
  theirs' additions after the entry they follow, so unchanged text is ours' byte for byte;
  conflicting expressions and descriptions get git's markers around that entry's lines only,
  other conflicts keep ours'; a clean merge that would not read back is refused. JSON
  (`model.bim`, PBIR `report.json`, `pages.json`, `page.json`, `visual.json`, bookmarks) merges
  in `crates/diff/src/merge.rs`: key by key, arrays of named items by name then `lineageTag`,
  `pageOrder` as a set, equal-length arrays of objects index by index; conflicts keep ours'
  value and are reported; a merge equal to ours returns ours' bytes, otherwise it is written
  with ours' indentation, line endings and final newline. Tests: `crates/tmdl/src/merge_tests.rs`
  and `crates/diff/src/merge_tests.rs` (two measures added on both sides, one expression changed
  on both, a reorder against an edit in ours' order, a rename by lineage tag with an edit,
  identical sides byte for byte, deletions, descriptions, noise annotations and `$schema`, a
  visual moved and retitled, `pageOrder`, hostile input), `crates/engine/tests/files/merge_tests.rs`
  (two branches of a generated project, TMDL and TMSL, edited through commands and merged file
  by file, then opened with both branches' measures and the card moved and retitled; a conflict
  with its report; refused files), `apps/bicraft-cli/tests/diff.rs` (the exit codes, the
  line-merge fallback, and a real `git merge` that conflicts line by line and merges clean
  through the driver), and the fuzz smoke targets `tmdl_merge` and `json_merge` with their
  cargo-fuzz targets. Limits in [diff.md](../dev/diff.md#merging-branches).

### G214. Language server, what G207 left (2026-12-21, closed 2026-12-21)

`bicraft-cli lsp` (G207, [lsp.md](../dev/lsp.md)) checks, completes and explains the DAX of TMDL files
and the `.dax` and `.m` files of a project. Not yet:

- **Want.** The M of a TMDL file's partitions and shared expressions checked, completed and
  explained in place (`m.validate`, `m.complete`, `m.hover` over the expression's lines, mapped
  back to the file); DAX completion in a TMDL file reading the whole expression, not only the
  cursor's line; TMDL formatting of a definition file; rename, references, document symbols and
  code actions (the fixes `model.analyze` offers); a `model.bim` model following unsaved edits;
  the saved files re-read when they change outside the editor, not only at the next save.
- **Done (2026-12-21).** The M of a TMDL file's M partitions (`source`) and shared expressions
  is checked (`m.validate`), completed (`m.complete`, the partition's table in scope), explained
  (`m.hover`) and given signature help (`m.signature`) in place, on the entry's line, indented
  below it or between ``` fences, the positions mapped back to the file's lines and UTF-16
  columns (`crates/lsp/src/embedded.rs`). DAX completion, hover, signature help and go to
  definition in a TMDL file read the whole expression the cursor is in, with its table as the
  home table. Document symbols (a TMDL file's tables, columns, measures, hierarchies, partitions,
  expressions, functions and roles; a `.m` file's queries and steps, `bicraft_mlang::outline`; a
  `.dax` query's `DEFINE` items) and references (every use of a table, column or measure in the
  project's TMDL DAX and open `.dax` files, found by the DAX rename's reference finder,
  `Renamer::spans`, as `model.usage` resolves them). Rename of a table, column or measure: the
  engine's rename runs on a copy of the model (its refusals answered), then one workspace edit
  rewrites the DAX references (`Renamer::edits`), the declaration and the TMDL entries naming the
  object (`ref table`, relationships, `sortByColumn`, hierarchy levels, row filters,
  perspectives), checked by reading the edited files back against the engine's result. Quick
  fixes (code actions) in a TMDL file: the fixes `model.analyze` offers for its model rules'
  findings that one entry's edit writes (a sort-by cycle's `sortByColumn` removed, a second active
  relationship made inactive), checked the same way. Files changed outside the editor: on
  `workspace/didChangeWatchedFiles` the project they belong to is read again from disk (its open
  buffers in place) and its open files checked again; the server registers for `*.tmdl` and
  `*.bim` changes when the client allows it.
- **Done (2026-12-21), the rest.** Formatting of a TMDL file (`bicraft_tmdl::format_document`):
  the writer's indentation, blank lines and spacing, the DAX and M laid out by `dax.format` and
  `m.format`, every entry, description, annotation, unknown property, order and line ending kept;
  the result is read back and must give the same entries as the file, else no edit is returned and
  the reason is logged; a file that does not parse gets no edit; a second pass changes nothing. A
  `model.bim` project follows the open `model.bim` buffer (`.dax` and `.m` diagnostics,
  completion, hover), keeps the last model read while the buffer does not read and says where it
  breaks, and go to definition answers the object's line in it. A rename rewrites the bodies of a
  `.dax` query's `DEFINE FUNCTION`s, which the references now list too.
- **Deliberate limits** ([lsp.md](../dev/lsp.md#limits)). Rename and quick fixes need a TMDL model;
  the `model.bim` file itself gets diagnostics only; TMDL formatting keeps the DAX of a
  user-defined function as written.
- **Where.** `crates/lsp` (`features.rs`, `project.rs`).
- **Effort.** M.
### G222. Report authoring frictions (2026-12-21, closed 2026-12-21)

Points users of other tools raise when building reports (public user forums, 2026-12-21), not
checked in BIcraft.

- **Want.** An audit table in `docs/dev/desktop.md`, then: the Format pane shows the clicked visual's
  cards wherever it is clicked (its empty space, inside a group); several selected visuals
  formatted at once (shared cards, mixed values, one undo step, through a command); the Data
  pane's search staying immediate on a model of 10,000 columns and measures; a list slicer's
  whole row as its click target, long labels cut with a tooltip, its box at 3:1 contrast in every
  theme.
- **Done (2026-12-21, branch `feat/g222-authoring-ease`).** The audit table is in
  [desktop.md](desktop.md#report-authoring-frictions-g222-2026-12-21). Several selected visuals
  are formatted at once: the Format pane shows the cards they share (General, and a type's own
  cards when they are all of that type), a value that differs as Mixed, and sends each edit once
  with `visuals` (new on `visual.format`, `visual.set_title`, `visual.axis`,
  `visual.tooltip_page`: one undo step, all or nothing). A selected group's pane offers Select
  its visuals. The Data pane builds its field trees once per snapshot and filters them once per
  keystroke; Enter or Down arrow in its search box focuses the first match. A cut slicer label
  shows whole in its tooltip, and the partly selected Select all box is outlined at 3:1 in every
  built-in theme. Already met and now tested: the Format pane follows a click anywhere in a
  visual, the whole list slicer row is its click target; already met: the keyboard selection,
  the dropdown list kept inside the window.
- **Done (2026-12-21, branch `feat/g222-size-position`).** The Format pane's General cards
  start with Size and position (`crates/ui/src/size_card.rs`), for one visual, several selected
  ones or a group: width, height, X and Y in report pixels, a box each (the value they share, or
  Mixed in the box's hint and its accessibility name), and Lock aspect ratio (view state: a new
  width or height keeps each visual's ratio). Tab reaches every box, Enter or leaving the box
  commits, Escape restores. An edit is one `visual.move` over all the visuals with the new
  `within_page` flag (one undo step, all or nothing): a rectangle off the page, a size past the
  engine's limit or a text that is no number is refused, the visuals stay where they were and
  the card says why.
- **Kept as Desktop does.** A click on a visual under another's transparent area selects the
  topmost one (the Selection pane and Tab reach the one under it).
- **Where.** `crates/ui`, `crates/render`, `crates/engine`.
- **Effort.** S.
### G212. Continuous axes reduced while evaluated (2026-12-21, closed 2026-12-21)

Since 2026-12-20 (G165) a line, area or column chart over a continuous (number or date) axis
draws its whole range, reduced to at most 3,500 points (`docs/dev/render.md`, "Continuous axes past
their points"). The reduction runs after the whole result is evaluated: on 1,000,000 categories
that costs 3.9–4.3 s before the drawing (measured 2026-12-21: release build, one core of a small
Linux machine, a line of Sum(Y) by a 1,000,000-value number column, three runs; the same range
read again from the kept result takes 1.7 ms). The first display of that chart took 10.6–10.9 s
in the same run, most of it the test's own table being generated by Power Query, which is not
separated from the snapshot's share.

- **Want.** The range reduced while it is evaluated: the axis cut into the intervals the drawing
  keeps, each series' lowest and highest point (and the first and last category) computed per
  interval in one pass over the column store, without making one group per category; the
  points drawn stay the same as today's (a test comparing both on the same data). Then measure
  again on the same case and on a model whose data is already loaded (a PBIX), separating the
  snapshot's evaluation from the data load. Target, estimated: under 0.5 s for 1,000,000
  categories on one core.
- **Where.** `crates/engine/src/visual_rows.rs` (`reduced`), `crates/render/src/sampling.rs`
  (`continuous_keep`), the evaluator's grouping over storage (`crates/engine/src/preview_eval_storage.rs`).
- **Effort.** M.
- **Done (2026-12-21, branch `perf/g212-continuous-reduce`).** Measured first (release build with
  the engine at 16 codegen units, one Windows laptop shared with other builds, a line of Sum(Y)
  by a 1,000,000-value number column, the data loaded from a PBIX saved and reopened): the whole
  range took 3.6–5.3 s, of which 0.75–1.3 s grouping (1,000,000 categories go past the general
  evaluator's 20,000 combinations to the row-by-row evaluator), 0.36–0.51 s sorting and writing
  1,000,000 rows as JSON, and 2.4–3.5 s choosing the points from the JSON (copying the kept
  result, a text per category for its identity, maps). Now:
  - the points are chosen while the result is evaluated, from its sorted rows before they are
    written (`preview::finish_data`, `continuous_kept`, asked by `PreviewLimits::reduce` for a
    chart's whole result in `visual.rows`); only the rows kept are written and kept for the next
    windows, and `cut_chart` takes the choice from the result (`visual_rows::REDUCED`). A chart
    with visual calculations, "Show value as" or anomaly detection is still reduced once
    written (those read every row), as is a result past 1,000,000 rows (refused as before);
  - one rule for both (`bicraft_render::keep_points`, `continuous_keep` reads JSON through it):
    rows in the axis' order are numbered without a lookup, values told apart without writing
    their text, each line's extremes in a table: 46 ms for 1,000,000 categories where the maps
    took 0.48 s (release, same machine);
  - the row-by-row evaluator keeps its groups' values in one vector and finds a group of one
    table by its place instead of its key's hash.

  `visual.rows` now takes 0.54–1.06 s for the same range (12 runs on the shared machine, most
  0.6–0.8 s; the snapshot of its first 1,000 rows took 0.43–0.93 s in the same runs), about 5×
  faster; read again 2–5 ms. The memory kept for the next windows holds the 3,499 rows drawn,
  not 1,000,000. The points drawn are the same: `a_continuous_axis_reduced_while_evaluated_draws_the_points_reduced_once_written`
  compares both ways on three series with blanks and a spike, over a date and a number axis,
  and failed with the values read from the wrong row; `the_points_kept_are_those_of_the_plain_rule_whatever_the_rows_order`
  compares the rule with a plain writing of it and failed with the series folded together or
  a tie in place taken for a new category.
- **Left after the first step.** The target (under 0.5 s, estimated, on one core) was not met:
  the grouping still made one group per category (0.22–0.36 s of the runs above), the 1,000,000
  rows were still sorted (0.08–0.13 s) and turned into values for the choice (0.15–0.2 s).
- **Done, second step (2026-12-21, branch `perf/g212-codes-reduce`).** A line of sums, minimums,
  maximums, counts (`COUNT`, `COUNTROWS`) or averages of the axis' own table, or of a table
  related to the axis' many-to-one, with one axis column and at most one legend, sorted by its
  axis (up or down), takes its points straight from the column store's codes
  (`crates/engine/src/preview_axis_codes.rs`, tried first by `preview::compute` when
  `PreviewLimits::reduce` asks): each row reaches its axis and legend codes through the
  row-by-row evaluator's `Reach` and adds to its slot's accumulators (`Eval::leaf_accs`, the
  same as the evaluator's, now over any row-to-slot table), the axis' values are sorted once
  each (not at all when the dictionary is in order), the stretches are cut and searched as
  `bicraft_render::keep_points` cuts them, over the points listed once in the rows' order, and
  only the rows of the points kept are made, then sorted. No group per category, no row per
  category, no JSON value per category. Anything it does not reproduce exactly is chosen from
  the evaluated rows as before: other aggregations, iterators, a sort by a value, other grouping
  columns, a sort-by column, two axis values at one place or written alike (dates within one
  second), dates and numbers on one axis, conditional formatting, measure filters, error bars,
  anomaly detection, visual calculations, "Show value as", items with no data, more than
  8,388,608 axis × legend values. The reason shows in the Performance analyzer: `visual.rows`
  now records the whole result it evaluates (`cause: "window"`, no render time expected), whose
  detail says `continuous_axis: {points_from: "codes"}` or `{points_from: "rows", reason}`.
  The rule follows Desktop 2.161.851.0's budget per legend series (G165, commit d32655a9): no
  reduction up to 3,500 categories × legend series, then the most bins whose categories kept
  stay within the budget (`bicraft_render::most_bins`, shared by `keep_points` and the codes).

  Measured (release build, BIcraft's own numbers, a Windows laptop at 24–46 % CPU load from
  other sessions, the PBIX of a 1,000,000-row table saved and reopened, a line of Sum(Y) by a
  1,000,000-value whole-number column and by a 1,000,000-value date column): the evaluation of
  the whole range (the Performance analyzer's `evaluation_ms`) took 125–152 ms on the number
  axis and 121–162 ms on the date axis (12 runs each), 115–139 ms pinned to one core (5 runs
  each), the data load included (a run without a warm-up took the same). `visual.rows` as a
  whole (its JSON included, wall time over 9 runs, medians) took 203–221 ms on the number axis
  and 207–214 ms on the date axis, where the first step's build took 538 ms and 911 ms on the
  same machine in the same minutes: about ×2.5 and ×4.3 faster, ×17–25 faster than before G212.
  The points drawn are the same:
  `a_continuous_axis_reduced_from_its_codes_draws_the_points_of_the_evaluated_rows` compares
  both paths on three legend series over a date and a number axis, a related axis (dates with
  a legend; numbers with six values, `COUNTROWS` among them; numbers with a legend and a filter;
  dates sorted down), with blanks, ties, a spike and keys the axis does not hold; it failed
  with each line's highest point dropped and with the first point among equal lows not kept.
  Closed: the target is met with room on one core.

### G221. Power Query editor responsiveness (2026-12-21, closed 2026-12-22)

Users of other tools report that renaming one applied step re-runs the preview for minutes and
that long queries make the editor sluggish (public user forums, 2026-12-21). BIcraft's editor was
not measured on such queries.

- **Want.** Measured on a 30-step query over a 1,000,000-row file (BIcraft's own numbers): no
  evaluation for renaming a step or the query; the cached preview for a step already evaluated;
  an edit of step k re-evaluating from k only; previews in the background, cancelled by a newer
  edit, reading only the rows shown where the steps allow; every column action working on many
  selected columns at once.
- **Where.** `crates/ui` (the editor), `crates/engine` (`query.*`), `crates/data`.
- **Effort.** M.
- **Done (2026-12-21, branch `perf/g221-query-editor`).** Measured by
  `crates/ui/src/tests/pq_speed_tests.rs`: the editor's window driven as it runs, each command
  on an engine session and timed, over a generated CSV of 1,000,000 rows and a 30-step query
  (filters, added columns, a merge, a group by, a sort, renames, type changes). BIcraft's own
  numbers: one Windows machine (AMD Ryzen AI 9 365, 32 GB), `cargo test --release`
  (`BICRAFT_PQ_BENCH_ROWS=1000000`), one run each; the run before ran beside another build of
  this branch, the run after on a quiet machine. Evaluations are the evaluating commands sent
  (`query.preview`, `query.folding`), time is their time on the session.

  | Action | Before | After | Kept step tables | Keys by structure |
  |---|---|---|---|---|
  | Open the editor (last step shown) | preview + folding, 95.0 s | preview 41.1 s + folding 0.007 s | preview 26.0 s + folding 0.002 s | preview 32.3 s + folding 0.002 s |
  | Select step 20 (not yet shown) | preview, 37.0 s | preview, 39.9 s | preview, 0.003 s | preview, 0.003 s |
  | Select the last step (already shown) | preview, 38.6 s | none (0.02 s) | none (0.01 s) | none (0.02 s) |
  | Click five steps in a row | (not measured) | 2 previews, 1.3 s | 2 previews, 1.1 s | 2 previews, 1.3 s |
  | Rename the step shown | preview + folding, 102.3 s | none (0.04 s) | none (0.13 s) | none (0.04 s) |
  | Rename the query | none (0.4 s) | none (0.04 s) | none (0.06 s) | none (0.03 s) |
  | Move step 28 up | preview + folding, 109.0 s | preview 36.6 s + folding 0.008 s | preview 29.1 s + folding 0.001 s | preview 0.003 s + folding 0.002 s |
  | Add a step at the end | preview + folding, 114.5 s | preview 55.3 s + folding 0.009 s | preview 0.002 s + folding 0.001 s | preview 0.003 s + folding 0.002 s |
  | Edit a step below the group by | (not measured) | (not measured) | preview 0.003 s + folding 0.001 s | preview 0.003 s + folding 0.002 s |
  | Edit step 3 | preview + folding, 61.2 s | preview 0.14 s + folding 0.011 s | preview 0.061 s + folding 0.001 s | preview 0.089 s + folding 0.002 s |

  What changed: `query.folding` says every step of a query that calls no connector, with none
  allowed, is not folded without evaluating it (each step's probe evaluated its sources whole,
  and the editor sent it after every edit); the editor keeps each step's preview once read
  (`crates/ui/src/pq_cache.rs`, 32 MiB, least recently used dropped) under a key of the steps up
  to it, the folder, the connectors and the other queries' drafts, so a step shown again
  evaluates nothing and an edit drops the previews of the steps from it down; a renamed step or
  query moves the previews and folding indicators to the new names; one preview is read at a
  time and steps clicked meanwhile wait, only the one shown last being read next; Home ›
  Refresh preview forgets the previews kept. Previews were already read on the session's worker
  thread (the window never waits), and only the first rows of each step where the steps allow
  (`crates/data/src/m/eval/prefix.rs`: an edit of step 3 reads its first rows). Every column
  action takes every column picked (none was capped): Remove columns, Change type, Replace
  values and the header menu's Remove columns on 50 of 60 columns. Tests: the measured run's
  counts at 20,000 rows, a preview cache unit test and the 50-column test in
  `pq_speed_tests.rs`, `a_local_query_is_not_folded_without_being_read`; each count seen failing
  with its change taken out.
- **Done (2026-12-21, branch `perf/g221-step-reuse`).** The third column of the table above is
  a release run of the same test on the same machine, beside other sessions' builds (six
  compiler processes still running when it ended), one run. The session keeps the tables of a
  query's steps that a preview evaluated whole (`crates/data/src/m/eval/reuse.rs`, 128 MiB per
  session, one table at most a quarter of it, least recently used dropped), under a key of the
  step's text and of the steps it reads, the files it read (size and change time, checked again
  before use), the other queries, the connectors, the privacy levels and the culture. A preview
  after an edit of step k starts from the kept tables above k; a kept table carries the privacy
  levels of its data, so the firewall still sees them. Tables holding nested values, steps
  reading a connector or the clock, and tables read lazily are not kept
  ([formats/data-sources.md](../formats/data-sources.md), *Step tables kept between previews*).
  `query.preview` answers `kept_steps` and `evaluated_steps`, takes `refresh` (Home › Refresh
  preview sends it: the kept tables are dropped). A newer preview for the same editor stops the
  one being read: the desktop's worker passes a flag per request through
  `Session::execute_with_cancel` to the evaluator, which checks it where it checks its time
  budget; a stopped preview answers `cancelled by the client`, keeps nothing and shows nothing.
  Tests, each seen failing with its change taken out: `pq_speed_tests.rs` (an edit of a step
  below the group by evaluates none of the steps above it, `Sorted` read from a kept table;
  `a_newer_step_shown_stops_the_preview_being_read`), and in `crates/data/src/m/tests_reuse.rs`
  `an_edit_below_a_group_by_starts_from_the_step_above_it`,
  `a_source_file_changed_on_disk_is_read_again`, `a_cancelled_evaluation_stops_and_keeps_nothing`,
  `a_kept_table_carries_its_private_data_through_the_firewall`; `hostile_steps_still_fail_with_reuse`
  guards that a self-referencing step and a 2 MiB step text still give the same errors.
- **Done (2026-12-22, branch `perf/g221-structure-keys`).** The last column of the table is a
  release run of the same test on the same machine (built without link-time optimization), beside
  other sessions' builds, one run: *Move step 28 up*, measured after a step above it was renamed,
  starts from the kept tables instead of reading the file (29.1 s before).
  - A step's key is its expression with each step it names replaced by that step's key
    (`crates/data/src/m/eval/step_keys.rs`), so a rename, or a move that changes nothing a step
    reads, keeps the tables. The names stay in the key where they are shadowed, for a step naming
    itself, `@` and cycles, and for what may see more than values (`#shared`, `#sections`,
    `Expression.Evaluate`, `Value.Metadata`, `Value.Expression` and the expression trees). Fixed
    with it: a step reading a query through `#shared`, which is null unless the query names it
    somewhere, could be read from a table kept before another step named it.
  - A newer preview stops the one being read over the network too: the desktop app gives such a
    command a connection of its own and closes it (`Client::command_until`), the browser app aborts
    its `fetch`, and the server raises the flag of that request alone. Closing the tab stops it too.
    The browser's half is compiled for wasm32 and not run in a browser.
  - Keeping the large steps above a group by was measured: worth it for the group by's input kept as
    columns, not done here ([G244](#g244-editing-a-large-power-query-step-above-a-group-by-2026-12-22-closed-2026-12-23)).
  - Tests, each seen failing with its change taken out: `a_renamed_or_moved_step_keeps_the_tables_below_it`,
    `a_step_reading_shared_follows_the_queries_named_elsewhere`,
    `a_kept_table_equals_the_evaluated_one_on_generated_queries` (`tests_reuse.rs`),
    `a_long_query_over_a_large_file_evaluates_only_what_changed` (`pq_speed_tests.rs`),
    `a_driven_source_is_told_which_command_to_stop` (`source.rs`),
    `a_stopped_command_stops_on_the_server_alone` (`remote_tests.rs`).
- **Limits kept.** Tables holding nested values (a merge's column before it is expanded, records,
  lists) and steps that read a connector or the clock are evaluated again each time: the first hold
  values of the evaluator, the second have no stamp that says they are unchanged. After a query is
  renamed, the other queries whose M was rewritten read their steps again when shown.

### G145. Date table generator (2026-12-03, closed 2026-12-22)

- **Status.** Closed 2026-12-22. Asked by the
  maintainers: a date table made in one step, as a standard model object, without hurting
  interoperability.
- **Done (2026-12-03).** `model.add_date_table` (Model › Calculations › New date table, the command
  palette, CLI and MCP; [mcp.md](mcp.md) "Date table generator") adds a table of one row per day:
  by default a calculated table `ADDCOLUMNS(CALENDAR(DATE(…), DATE(…)), …)` written as
  `table.import {dax}` writes one (`calculatedTableColumn`s, [formats/parameters.md](../formats/parameters.md)),
  or with `source: "m"` an import table whose M query (`List.Dates`, `Table.FromColumns`,
  `Table.AddColumn`) is written as `table.import {m}` writes one. No new stored shape: the date-table
  mark (`dataCategory` `Time`, `isKey` on Date), `sortByColumn` and `summarizeBy` are those of
  [formats/model-objects.md](../formats/model-objects.md), the relationships those of
  `relationship.add {active: true}`, auto date/time off the `__PBI_TimeIntelligenceEnabled`
  annotation of the Options page. Bounds typed or from the model's import date columns in whole
  calendar years, 1900–2200 and at most 100 years; fiscal year named by the year it ends in;
  week numbering from the chosen first day (`WEEKNUM` return types 1, 2, 12–16; `Date.WeekOfYear`)
  or ISO weeks (`WEEKNUM(…, 21)`, ISO year from the week's Thursday); month and day names are
  literals from `bicraft_locale` (DAX `FORMAT`'s names for DAX, Power Query's for M); holidays
  only from the list given. One undo step, nothing changed on failure. Tests in
  `crates/engine/tests/model/date_table_tests.rs` (hand-checked fiscal and ISO days from both
  the DAX and the M table, auto bounds, mark and relationship with one undo, an ambiguous
  relationship refused, invalid params, a PBIP TMDL round trip whose `model.refresh` and reopened project load every column and one row per day; seen red with a fiscal, ISO-year,
  relationship or bounds fault put in) and `crates/ui/src/tests/date_table_ui_tests.rs` (the
  dialog, its live-region result, French, the palette entry); the hostile-params sweep covers the
  command.
- **Checked in Desktop (2026-12-22, Power BI Desktop 2.161.851.0, branch `feat/desktop-opens-our-files`).** Date tables in DAX and in M, with English and
  French names, marked and related, open with no message, show the values BIcraft shows, and are
  saved with nothing lost. With the DAX source, the mark's date checks are not run on the rows: they
  are one per day by construction; with the M source they are.
- **Effort.** S.
### G246. Scrolling a visual while its page is drawn (2026-12-22, closed 2026-12-22)

Found by the UI speed scenarios ([ui-perf.md](ui-perf.md), `crates/ui/src/tests/speed_scroll.rs`).
Done on 2026-12-22 (#35): every move counts from the position the app holds (`App::scroll`), the
thumb is drawn at that position before the page is, and the page last asked for stands in while
the next one is drawn ([render.md](render.md#scrolling-while-a-page-is-drawn-2026-12-22-g246-35),
tests in `scroll_moves_ui_tests.rs`).

Done the same day, on visuals of 1,000,000 rows: a window after the first only reads its own rows.
A profile of the waits showed the causes in the windows, not in the evaluator: a table's and a
matrix's results passed the 256 MiB kept for windows (299 MB, and 227 MB plus the matrix's body
rows) and were evaluated again at each window; a matrix's and a chart's windows copied the whole
result and wrote a text key per row (3 to 6 s). Results are now kept with their rows packed and
their body rows, categories and multiples numbered once (`visual_rows::Held`,
`crates/engine/src/packed_rows.rs`), and a matrix's members are found by their parent, not by
reading a level whole for each (`outline`, `crates/render/src/tables.rs`). Rows not read yet are
pale lines at their place, and after half a second the visual says it is reading them.
Measures: [ui-perf.md](ui-perf.md#large-visuals-after-g246-2026-12-22); rules:
[render.md](render.md#scrolling-while-a-page-is-drawn-2026-12-22-g246-35). The first window's
own wait was [G247](#g247-the-first-window-of-a-large-visuals-rows-2026-12-22-closed-2026-12-23).

### G252. Names resolved by address in the DAX evaluator (2026-12-22, closed 2026-12-22)

- **Status.** Closed 2026-12-22.
- **Done (2026-12-22).** A resolved reference is kept by the name written: its table, name and
  variation (`KnownRef`, `Engine::known_ref`, `keep_ref`), which name one column wherever they are
  written; a reference without its table, or one a measure shares its name with, is resolved each
  time. `against_constant` is gone: `Engine::column_against_constant` looks at the two expressions'
  forms first. The other keys by address were read and stay: `once::Parts` and a visual
  calculation's running sums hold their expressions for as long as the key, the others keep the
  `Arc` they name. On 200,000 rows evaluated one by one (test build, five
  runs of each code in turn), arithmetic, two columns compared, a condition over `ADDCOLUMNS` and
  `CONCATENATEX` take the former time within the runs' spread; a column compared with a constant
  197 ms against 171 ms. Test:
  `an_expression_at_the_address_of_a_former_one_is_read_for_itself` (it replaces the sides of one
  boxed comparison in place), seen failing on the former code (`W[Day].[Year]` read as `W[Day]`).
- **Gap.** `Engine::refs` and `against_constant` (`crates/engine/src/preview_eval.rs`) are keyed by the address of an expression. An expression freed during an evaluation leaves its address to a later one, which then takes the old answer when its written name is the same. The case where the names differ was wrong and is fixed since 2026-12-22 (`Engine::known_ref`); two unqualified `[c]` of different tables, and a column beside its variation, are still not told apart. No wrong answer is known.
- **Want.** A key an expression cannot share with another (an id given when it is parsed or built), or no cache where one cannot be given; a test that reuses addresses on purpose; no slower on the engine bench.
- **Effort.** S.

### G250. Sorting by the model's language (2026-12-22, closed 2026-12-22)

- **Status.** Closed 2026-12-22; the rest is
  [G253](../gaps-open.md#g253-texts-still-listed-in-another-order-than-the-models-language-2026-12-22).
- **Done (2026-12-22).** `TextOrder` (`crates/collation/src/desktop.rs`) orders the
  texts of the engine and the renderer and is made from the model's culture: their comparing
  functions take it, so no caller can leave the language out. It covers DAX's
  `<`, `<=`, `>`, `>=`, `ORDER BY`, `START AT`, `MIN`, `MAX`, `MINX`, `MAXX`, `TOPN`, `TOPNSKIP`,
  `CONCATENATEX`, `RANK` and the window functions, `FIRSTNONBLANK`; a visual's rows, legend,
  matrix columns, small multiples and sparkline points; visual calculations; range filters; the
  Data view, a column's values and slicers; exports. `=`, groups, sums and relationships do not
  take it. A model without a language, or in en-US, keeps its orders. The ranks kept with a
  decoded column are made again when the model's language changes, and aggregations kept between
  sessions are looked up by it too (they hold each group's lowest and highest text). Places of
  2,000,000 different names (test build, nine runs before and after, in turn, beside other builds:
  5.9 to 7.6 s each): median 6.7 s in en-US and 6.5 s in fr-FR, 6.1 and 6.2 s before. Tests:
  `a_models_language_groups_texts_as_desktop` now compares the rows in Desktop's order,
  `dax_orders_texts_by_the_models_language`, `visuals_and_lists_order_texts_by_the_models_language`,
  `equality_does_not_follow_the_language`, `a_column_already_sorted_follows_a_new_language`,
  `aggregations_are_kept_between_sessions`, `a_legend_follows_the_models_language`,
  `a_language_orders_texts_as_the_writer_stores_them`.

Found while opening BIcraft's files in Power BI Desktop 2.161.851.0 (2026-12-22,
`crates/engine/tests/desktop/text_languages.json`): Desktop sorts a text column in the order of
the column's language, and so shows a fr-FR model's `cote`, `côte`, `coté` (accents compared from
the end) and a tr-TR model's `ILIK`, `ışık`, `ilik` (`ı` before `i`). The PBIX writer stores those
orders; BIcraft's own visuals, exports and `ORDER BY` use the default order for every model
(`bicraft_collation::desktop::sort_key` has no culture): `cote`, `coté`, `côte` and `ILIK`, `ilik`,
`ışık`. The rows, groups and sums are the same.

- **Want.** The evaluator's sorts, `MIN`, `MAX`, `TOPN` and the visuals' orders by the model
  culture's `Collation`, compared with recorded orders of several languages. Whether `<` and `=`
  between two texts also follow the language was not observed: only en-US models were.
- **Where.** `crates/collation/src/desktop.rs` and its callers in `crates/engine/src/preview*.rs`,
  `crates/render/src/data.rs`.
- **Effort.** M.

### G260. The AppImage on a system without its window's libraries (2026-12-22, closed 2026-12-22)

The AppImage catalogue's automatic test ran `bicraft-0.11.1-x86_64.AppImage` on a minimal Ubuntu
22.04 under Xvfb: instead of a window, winit's loader panicked with "Library libxkbcommon-x11.so
could not be loaded". The AppDir carried no library, and the smoke test never opened a window on
Linux.

- **Done (2026-12-22).** The libraries a Linux window loads by name are audited
  ([desktop.md](desktop.md#the-libraries-of-the-window)). The AppImage carries nine of them from
  pinned Ubuntu 22.04 packages (`xtask/src/dist/libs.rs`), used only where the system lacks one: the
  app checks before it opens its window (`apps/bicraft-desktop/src/window_libs.rs`) and then
  replaces itself with its second entry in the image, whose search path reaches them. Where a
  library is still missing, in the archive or because it stays the system's, the app names it and the
  package to install on Debian, Ubuntu, Fedora and Arch and ends with exit code 1; without a graphics
  driver it says which packages have one. Licences, notices and bill of materials list the nine. The
  smoke test checks that each loads from the image and, with `Xvfb`, opens the AppImage's window
  twice; the release workflow installs it.
- **Effort.** S.

### G241. Standard deviations by group (2026-12-22, closed 2026-12-23)

- **Gap.** `STDEV.P` and its family over a column of many values scan the fact once per group, on one thread (4.9–5.1 s, about 0.2 s estimated).
- **Evidence.** Finding 10 of the [engine review of December 2026](design-engine-review-2026-12.md): its workload, load, places in the code and risks. BIcraft's own numbers.
- **Want.** The change that finding describes, with results identical to today's (last digits of doubles only where the review says so), checked against the general path.
- **Done (2026-12-23).** One scan on every thread gives the values each group holds and their rows
  (`value_counts`, `crates/scan/src/lib.rs`), from which each group's result is computed as before,
  over its values in the same order: `STDEV.P`, `STDEV.S`, `VAR.P`, `VAR.S` and `MEDIAN` over 10 M
  rows, 2.4–7.4 s → 0.16–0.39 s, the same bits
  ([storage-engine.md](storage-engine.md#requests-preview_eval_storagers),
  [benchmarks-log.md](benchmarks-log.md#standard-deviations-and-medians-by-group-2026-12-23)). A query
  ([storage-engine.md](storage-engine.md#requests-preview_eval_storagers),
  [benchmarks.md](benchmarks-log.md#standard-deviations-and-medians-by-group-2026-12-23)). A query
  whose memory cap does not leave 24 bytes per row keeps the scan per group.
- **Effort.** M.

### G247. The first window of a large visual's rows (2026-12-22, closed 2026-12-23)

Left by G246 (#35). A table or a list slicer of 1,000,000 rows waited about 1.7 s for the first rows
read past the snapshot's ([ui-perf.md](ui-perf.md#large-visuals-after-g246-2026-12-22); about 4 s on
a busy machine): the visual's whole result is evaluated then, once, and every later window is cut
from it. A matrix and a chart evaluate theirs when their page opens.

- **Want.** The first window in under a second.
- **Profile** (release build, the table of `speed_scroll.rs`, 1,000,000 rows, one busy Windows
  machine): of 2.2–2.6 s, the groups and their values and a row of values for each about 1 s,
  sorting those rows 0.6–0.7 s, writing them as JSON 0.45–0.55 s, packing them 0.34 s, freeing them
  0.2 s.
- **Done.** The whole result is kept as columns, codes and numbers, with the order of the rows
  (`crates/engine/src/preview_columns.rs`;
  [storage-engine.md](storage-engine.md#windows-of-a-large-result-preview_columnsrs-2026-12-23-g247)),
  and the row-by-row evaluator finds a row's group with the quick hash the engine already had. Same rows,
  order, totals and later windows. Table: 2.4–2.9 s → 0.44–0.80 s; list slicer: 2.5–3.5 s →
  0.05–0.09 s, measured on `visual.rows`
  ([ui-perf.md](ui-perf.md#the-first-window-of-a-large-result-after-g247-2026-12-23)).
- **Kept as before** where the rows were still written: a value that is a text or a date, an order by
  two values, and what reads every row (measure filters, conditional formatting of cells, "Show
  value as", visual calculations, sparklines, items with no data), DirectQuery groups.
- **Effort.** M.

### G147. Icon gallery (2026-12-03, closed 2026-12-23)

- **Status.** Closed 2026-12-23, mostly done 2026-12-03. Asked by the maintainers:
  an Insert › Icons gallery and a command that puts an icon on a page as a standard Power BI
  object Desktop opens.
- **Done (2026-12-03).** The Lucide set (release 1.87.0, 2,177 icons, ISC with the Feather icons
  MIT) is vendored unmodified in `crates/lucide/vendor/` (`SOURCE.txt`, `LICENSE`, also under
  `licenses/lucide/` and in `about.licenses`) and packed, deflated, into the binary (152,189 bytes
  for 880,073 bytes of SVG; the French word list about 12 kB more). `icon.add` (Insert › Icons,
  CLI, MCP; [mcp.md](mcp.md) "Text boxes, images, buttons and page format") inserts an image
  visual whose SVG, recoloured (`color` or a theme swatch `theme_color`), sized and with its stroke
  width, is a registered `Image` resource, as `image.add` stores an SVG file, with the icon's name
  as alt text ([formats/icons.md](../formats/icons.md), which also says why this form rather than a
  `data:` URL). `icon.search` (the palette's Find icons) matches English words of the names, tags,
  categories and former names, and French ones from BIcraft's own list. The gallery searches as
  you type, draws the icons in the chosen colour, says the match count and the insertion through
  the status bar, and is reached by keyboard. Tests: `crates/lucide` (catalogue, search, styling),
  `crates/engine/tests/report/icons_tests.rs` (recoloured SVG, theme colour, PBIP and PBIX round
  trips, bad params, search), `crates/ui/src/tests/icon_gallery_ui_tests.rs` (search in English and
  French, pick, insert, live region), and the hostile-params sweep.
- **Checked in Desktop (2026-12-22, Power BI Desktop 2.161.851.0, branch `feat/desktop-opens-our-files`).** A PBIX with icons in hex and theme colours opens
  with no message, draws them, and is saved with nothing lost
  ([formats/icons.md](../formats/icons.md#what-desktop-draws-black-box-observation)).
- **Done (2026-12-23).** `icon.set` (Change icon in the icon's menu, the same gallery opened on it)
  changes an inserted icon's drawing, colour or line width in place; its size is the visual's, set
  by its handles or the General card. An icon in a theme colour follows the `theme.*` commands, in
  their undo step ([formats/icons.md](../formats/icons.md#changing-an-inserted-icon)). Tests:
  `an_inserted_icon_is_changed_in_place`, `an_icon_in_a_theme_colour_follows_the_theme` (PBIX saved
  over the old colour, PBIP), `icon_set_refuses_what_is_no_icon` (engine),
  `change_icon_opens_the_gallery_on_the_selected_icon` (UI).
- **Limit.** A theme changed in Power BI Desktop leaves the icons as they are until the next theme
  change in BIcraft: an image has no theme reference.

### G150. Translation spreadsheets (2026-12-03, closed 2026-12-23)

- **Status.** Closed 2026-12-23, mostly done 2026-12-03. Asked by the maintainers: translators need a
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
  ([formats/translations.md](../formats/translations.md), new note). The app's Export translations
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
- **Done (2026-12-23).** A culture column whose language is not in BIcraft's locale tables is added
  when it names its region (`cy-GB`), with a warning to check its spelling, in the preview too; a
  bare unknown language still refuses the file, so a short header (`Old`) is not taken for one.
  Test: `a_culture_whose_language_the_tables_lack_is_added_with_a_warning`. Power BI Desktop was not
  tried with such a culture.
- **Checked in Desktop (2026-12-22, Power BI Desktop 2.161.851.0, branch `feat/desktop-opens-our-files`).** A PBIX with translations imported from an edited CSV, a new
  culture included, opens with no message and is saved with every translation kept.

### G149. Query detail (2026-12-03, closed 2026-12-23)

- **Status.** Closed 2026-12-23, mostly done 2026-12-03. Asked by the maintainers: to tune DAX, a developer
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
- **Done (2026-12-23).** The scans of row iterators are listed: the tally of the rows by the values
  the expression reads (`iterate`, for one cell and for a grouping's cells at once), and the
  aggregation of an iterator over one column or a product. The expression's own evaluation stays in
  the evaluator's part. Test: `query_detail_lists_the_scans_of_row_iterators`.
- **Dropped.** `TOPN`: the grouped scans it reads were already listed, except those made by ranges
  of groups under a memory cap; choosing the rows is evaluation. The relationship indexes: built
  once per model, not per query. DirectQuery: the answer's `direct_query` entry has the SQL.
  Merging repeated requests: their number is what tells a slow query, and the list is capped.
- **Run in the browser (2026-12-23, Chromium, `bicraft-cli serve`).** The query detail of a `SUMX`
  shows its two parts and the row iterator's request.

### G244. Editing a large Power Query step above a group by (2026-12-22, closed 2026-12-23)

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
- **Done (2026-12-23, branch `claude/g261-loading`).** A kept table counts the memory it takes, a column
  several steps share once, and a text that repeats in a column is held once. The large tables above
  a small one are kept from the last one up, while they and the query's small tables take at most
  three quarters of the 128 MiB. G221's query over 1,000,000 rows, the last step shown again, 5 runs
  each on a shared cloud machine of 4 threads: after an edit of the group by 0.92 s (0.87–0.96) →
  0.11 s (0.10–0.12), of the step above it 0.94 s (0.81–0.95) → 0.10 s (0.09–0.12), three steps above
  0.92 s (0.81–0.92) → 0.14 s (0.12–0.14); the first preview 0.87 s (0.79–1.00) → 0.86 s (0.81–0.95).
  Tests, each seen failing with a deliberate mistake:
  `an_edit_of_a_group_by_starts_from_the_large_table_above_it`,
  `the_bytes_kept_are_counted_once_and_bounded`, `a_compact_column_has_the_same_cells`.

### G236. Refresh of large text columns (2026-12-22, closed 2026-12-23)

- **Gap.** A refresh makes a large text column canonical again at each stage (59–68 s, 35–44 s in a prototype).
- **Evidence.** Finding 4 of the [engine review of December 2026](design-engine-review-2026-12.md): its workload, load, places in the code and risks. BIcraft's own numbers.
- **Want.** The change that finding describes, with results identical to today's (last digits of doubles only where the review says so), checked against the general path.
- **Done (2026-12-22).** A text column made canonical once stays marked from loading to encoding, for every culture and import trimming; a relationship's unique side is checked on the column's distinct values. Files unchanged byte for byte (refresh of the customer table: 22.3–29.0 s, 46.6–54.4 s before).
- **Done (2026-12-23, branch `claude/g236-loading-leftovers`;
  [storage-engine.md](storage-engine.md), [benchmarks-log.md](benchmarks-log.md#columns-read-back-literals-and-views-into-columns-2026-12-23)).**
  [storage-engine.md](storage-engine.md), [benchmarks.md](benchmarks-log.md#columns-read-back-literals-and-views-into-columns-2026-12-23)).**
  Columns read back from storage are coded columns from the start, marked canonical once and given so to the
  evaluator and the writer; that a column's texts are stored as they are is told from hashes. A refresh
  that recomputes a calculated column of 1,000,000 rows, 7 stored columns: 17.1 s → 6.2 s, the column files the same byte
  for byte. A table never saved is read chunk by chunk into coded columns, and `relationship.add` keeps
  the checked column alone: to a table of 500,000 clients 3.3 s → 0.44 s. Every row of the file is still
  read, since a value that does not load is an error of the command. Tests, each seen failing with
  the change undone or a mistake put in it: `a_pbix_refresh_hands_over_canonical_text`,
  `an_unsaved_table_loaded_by_chunks_is_the_one_loaded_whole`,
  `a_column_from_its_codes_is_the_column_from_its_rows`.
- **Effort.** S.

- **Fixed (2026-12-22, Power BI Desktop 2.161.851.0, branch `feat/desktop-opens-our-files`).** The text columns of a file in another language than
  English said they followed en-US rules (`ColumnStorage.Locale` 1033): Desktop refused a tr-TR
  file, and regrouped fr-FR and de-DE texts when it refreshed them. They now carry the model
  culture's identifier (`bicraft_locale::lcid`, `Ctx::locale` in `crates/metadata`), and Desktop
  shows the texts, sums and relationships BIcraft shows, before and after its own refresh
  ([formats/vertipaq-system-tables.md](../formats/vertipaq-system-tables.md) §5). A file saved by an
  earlier version is corrected by refreshing its tables and saving it.

### G317. Long sums are refused as too deep (2026-12-23, closed 2026-12-23)

- **What.** A chain of more than about 250 operands joined by `+`, `-`, `*`, `/` or comparisons gets
  `too-deep`, although it is valid DAX: the parser builds a tree as high as the chain is long, and
  everything that walks a tree (binder, type checker, dependencies, evaluator) recurses that far.
  Chains of `&`, `&&` and `||` have no such limit since 2026-12-23 (they stopped at 128 operands,
  which long SVG and HTML texts pass): they give the same value however they are grouped, so they are
  built balanced (`crates/dax/src/parser.rs`, `balanced`). Regrouping sums would change their
  rounding, hence the results.
- **Fixed with it.** The limit counted levels of parentheses and operators but not the height of
  the tree: chains nested in each other's first operand (`((1+1+…)+1+…)+1+…`, 20 levels) made a tree
  thousands high and ended the process by a stack overflow in the binder. The height is now
  counted (`MAX_HEIGHT`, 256). Tests, seen failing: `nested_chains_do_not_overflow_the_stack`,
  `long_chains_of_associative_operators_are_accepted`.
- **Done (2026-12-23).** A chain of more than 128 operands joined by `+` and `-`, or by `*` and `/`,
  is one flat node (`Expr::Chain`, `crates/dax/src/ast.rs`), added up from left to right: the same
  bits as the tree. Every walk of an expression knows it (check, types, dependencies, renames,
  the best practice rules, the evaluator and its fast paths, visual calculations). A shorter chain
  stays the tree it was. Bounds: the length of the text; parentheses still nest 128 deep, and a chain
  counts as one level. The fast paths that
  need a tree (the simple measures of a visual, blocks of rows past 256 operations, sums of terms)
  leave a long chain to the general evaluator; a DirectQuery source is asked for it only where every
  operator is `+` or `-`. Tests, seen failing without it: `long_sums_and_products_are_accepted` (up
  to 100,000 operands), `long_sums_are_checked_like_short_ones`, `long_sums_are_evaluated_in_order`.
- **Done (2026-12-23, branch `claude/g97-functions-leftovers`).** The same node for chains of `^` and of
  comparisons, `IN` included, which stopped at 256 operands: each operator is checked as in a short chain, a
  comparison's value is a boolean for the next one, and a fast path that does not read a table leaves an
  `IN` to the evaluator, as it does for one alone. The evaluator's tree of cells (`preview_eval_cells.rs`) and
  the first, simpler evaluator (`preview.rs`) take no long chain: the general evaluator does. Tests, seen
  failing without it: `long_chains_of_ordered_operators_are_accepted` (100,000 operands),
  `a_long_chain_is_checked_as_a_short_one`, `a_long_chain_gives_the_value_of_its_short_steps`
  (`crates/engine/tests/model/long_chain_tests.rs`: 3,000 operands against the same operators in steps of 50, and
  against a sum in Rust).
- **Effort.** M. **Priority.** P3: no real measure with such a sum is known.
### G259. The browser app is larger than its budget (2026-12-22, closed 2026-12-23)

- **Gap.** The browser downloaded 9.60 MB in gzip (28.46 MB) before the first page, over the 8 MB budget of [webui.md](webui.md#size); 9.26 MB in v0.11.1, 3.95 MB on 2026-10-29. Later loads revalidate and download nothing.
- **Done (2026-12-23).** 7.17 MB in gzip (20.87 MB). What each part weighs is in [webui.md](webui.md#what-each-part-weighs). The icon gallery, the templates' names and pictures and the interface's languages are loaded from the server when they are used (`crates/parts`, `crates/ui/src/parts.rs`), with a message and "Try again" when it cannot answer; of the fonts egui brings only Hack is left, the server sends the glyphs of the others (`FaceServer::with_last`); `bicraft-ui` is compiled for size. 7.30 MB (21.19 MB) later the same day, with the app as the viewer.
- **Done (2026-12-23, branch `claude/g259-browser-size`).** 6.96 MB in gzip (20.79 MB), from 7.29 MB
  (21.61 MB) the same day: each of the four faces with Calibri's widths is loaded by the first text that
  needs it, and the page drawn again (`FaceSource::Part`, `crates/render/src/fonts.rs`); the 1:50m map was
  already out (G92). `wasm-opt` tried and not used: it takes less than 1 % off the download and the app
  starts later ([webui.md](webui.md#wasm-opt)). Looked at in Chromium without a window: the start of a
  workspace, a report, both galleries while they load and once here, the File view in light and dark, the
  reading view with and without tabs, Calibri before, after and without its faces. One thing was wrong and
  is fixed: a workspace without an open file said "No report in this file. Its model is in the Model
  view."; it says "Nothing open", with a button to its files. Not looked at in Firefox or Safari.
- **Where.** `apps/bicraft-web`, `crates/view/src/webui.rs`, `xtask/src/webui.rs`.
### G283. Small defects of the app's interface (2026-12-23, closed 2026-12-23)

From the interface review of 2026-12-22, checked one by one.

- **Done (2026-12-23), branch `claude/ui-leftovers`.**
  - A greyed control says why, in its tooltip and in the accessibility tree (`widgets::Why`): about 140
    buttons, menu items and fields did not (the bookmarks pane, the filters' erasers, the drill
    icons, the Power Query editor, the command palette, the dialogs). Every frame the UI tests draw is
    checked (`crates/ui/src/tests/greyed.rs`).
  - Long names and formulas: text fields already kept their width; the Model view's Properties
    pane, the formula bar's right side and the drop-downs of names (Home table, Sort by column, the
    relationships') grew. They keep their width (`long_names_and_formulas_move_nothing_out_of_the_window`).
  - Every ribbon tab fits a window from 1000 wide in English, French, German, Spanish and Portuguese:
    groups fold into one button when there is no room, and the Data view's Table tab has two columns of
    column tools, not three.
  - Mark as date table has its dialog (`crates/ui/src/mark_date_dialog.rs`): the table, its date
    column, what a date column must hold, and why a column does not qualify, read with one DAX
    query. The command checks again when it marks.
  - The colours of a command's form, the sparkline's among them, use the Format pane's colour
    control instead of a text box.
- **Done (2026-12-23), branch `claude/g128-surfaces`.**
  - A folded group has a key tip: its letter opens it on its buttons, each with the letter it has when the
    group is whole (`key_tips.rs`, `Level::Group`).
  - Unmark, in Mark as date table's dialog, runs `table.set {data_category: null}`, which clears the key
    too; the snapshot says which tables are marked (`date_table`).
  - The ribbon's fit is checked from 1000 wide in Japanese and Chinese too.
- **Kept as it is.** The reasons the command itself gives are in English, as every engine error. Why a
  drop-down or a field is greyed was read for each; the test checks that there is a reason, and that it
  is not the control's name.
- **Where.** `crates/ui/src/widgets.rs`, `ribbon.rs` (`folded`), `ribbon_layout.rs`, `mark_date_dialog.rs`.
- **Effort.** S.

### G277. A worksheet cut inside a comment gives a row too many (2026-12-23)

Found by a harder test of the walk of worksheets while working on G261; not fixed there.

- **Gap.** A worksheet read to its end is cut into pieces before a `<row` tag. The first piece is read as
  a whole text (`xml::Lexer::new` in `walk`, `crates/data/src/m/lib/source/par.rs`), so when its end falls
  inside a comment or a CDATA section that holds `<row`, the unfinished comment is taken as finished
  and the row written in it is read as a row of the sheet.
- **Evidence.** Generated sheets made of `<!-- <row r="1"><c><v>9</v></c></row> -->` or of cells whose
  value is `<![CDATA[1<row r="2">]]>`: the walk by pieces gives one row and one cell more than the walk
  of the whole text. Excel writes neither; other programs may write comments.
- **Want.** The first piece read as the start of a longer text (a byte order mark dropped, then
  `Lexer::piece`), and those two forms in `a_sheet_walked_in_pieces_gives_the_events_of_one_walk` often
  enough to be cut.
- **Where.** `crates/data/src/m/lib/source/par.rs` (`walk`).
- **Effort.** S.
- **Done (2026-12-23, branch `claude/g293-case-kept`).** The first piece is read as the start of a longer
  text, as the others are, its byte order mark dropped: a comment or a CDATA section its end cuts is
  walked again from there with the next piece. A usual sheet takes the same time: 600,000 rows of six
  columns loaded 8 times by each build in turn (`load_bench`, release, a shared cloud machine of 4 threads),
  median 0.37 s (0.33–0.44) before and 0.37 s (0.34–0.40) after. Test, seen failing without the change:
  `a_sheet_walked_in_pieces_gives_the_events_of_one_walk`, with sheets made only of those two forms.

### G293. Some values are still matched by lower case on the page (2026-12-23)

Found while listing the places that compare texts ([text-order.md](../dev/text-order.md)).

- **Gap.** The renderer and the HTML page look up a slicer's selected values, the point a click marks and the
  colour set for a value by lower case (`sel_key` in `crates/render/src/data.rs`, `same` in `hits.rs`, `selKey`
  in `crates/view/src/page.html`), where the engine filters by the stored value. Two values that differ by a
  case the language keeps apart are shown alike: with `ILIK` picked in a tr-TR model, or `École` in an en-US
  one, a slicer that lists `ilik` or `école` too ticks both and filters by one. Read in the code, not seen on a
  page.
- **Want.** The same identity as the engine's: `TextStorage` in a crate the renderer sees
  (`bicraft-collation`), or the positions of the selected values written in the snapshot, as
  `slicer.missing` is.
- **Where.** The files above; `crates/vertipaq/src/system/collation.rs`.
- **Effort.** S.
- **Done (2026-12-23, branch `claude/g293-case-kept`).** One identity, `TextIdentity` in
  `bicraft-collation`, which the VertiPaq storage is made of too. The renderer (the app, images, PDF)
  finds a slicer's ticks, a click's mark, a value's colour and a Gantt's categories by it. The web
  page, which has no collation, is given the values a selection or a colour names as its rows
  spell them (`bicraft_render::mark_texts`, [view-snapshot.md](view-snapshot.md)) and finds them by
  equality.
- **Other places read (2026-12-23).**
  - Wrong and fixed: `visual.analyze` and `visual.explain_anomaly` took `École` and `école` of an en-US
    model for one member (`visual_analyze.rs`); the Filters pane showed a value unticked when the
    report's filter spells it otherwise (`NORD` for `Nord`), though the engine filters by it
    (`filters_pane.rs`).
  - Right already: cross-filter and cross-highlight, slicer clicks and synced slicers, drill, expanded
    rows, drillthrough, report-page tooltips, bookmarks, See records and the data exports pass or compare
    the stored value, by `TextStorage` where they compare; image and PDF exports are the renderer's.
    Searches ignore case on purpose; Power Query compares by code units on purpose.
  - Left, none of which shows two values as one:
    [G369](#g369-a-setting-written-with-another-spelling-of-its-value-is-not-found-2026-12-23).
- **Tests**, each seen failing without its change: `a_value_is_found_by_the_models_language` (render),
  `the_page_is_given_a_named_value_as_its_rows_spell_it` and `a_point_is_told_apart_as_the_engine_groups`
  (engine), `the_page_keeps_apart_values_that_differ_by_case` (view, drawn under node), and
  `a_click_on_a_value_is_the_right_condition` (ui).
### G281. A visual over several joined tables is slow on MariaDB (2026-12-23, closed 2026-12-23)

Found while timing DirectQuery visuals on a real MariaDB 10.11.14 (G10).

- **Gap.** Over 5,000,000 rows on loopback, a visual grouped by a product's category and a calendar's
  year takes 5.5–6.7 s, no less than reading the rows back
  ([benchmarks-log.md](benchmarks-log.md#directquery-on-a-real-postgresql-and-a-real-mariadb-2026-12-23)).
  The server spends about 4 s joining every sale to one table by its primary key, and 5 s more
  grouping by a text.
- **Known.** Grouping the sales by one of their own keys takes 1.5 s (505 products) to 2.4 s (100,000
  customers); by product and day, 553,417 groups, 64–67 s with MariaDB's default 16 MB of memory for a
  temporary table and 9.5 s with 256 MB. `join_cache_level=8` changed nothing. A key without an index
  is worse: 20,000 sales joined to 1,096 days on an unindexed date took seconds, the table scanned for
  each sale (seen in the process list, not timed).
- **Want.** The fact grouped by its keys first and the groups joined, where the keys make few groups; the
  reason in the note when a key has no index.
- **Where.** `fewer_joins` in `crates/engine/src/preview_dq_agg.rs`; the statement in
  `crates/data/src/m/remote.rs` and `crates/mysql/src/sql.rs`.
- **Effort.** M.
- **Done (2026-12-23).** Measured on MariaDB 10.11.14 over 5,000,000 rows, one statement at a time,
  indicative (a compiler ran beside): grouping the sales by their keys first (553,417 groups of
  product and day) in a derived table and joining those did not end in 40 s, and on PostgreSQL 16
  took 3.8 s instead of 0.9. What the join costs is looking up each sale's key in the table merged into
  the statement; with the joined `SELECT` kept as a table of its own the server indexes it by the key:
  14.2 → 7.7 s for two dimensions, and 1.7 → 0.04 s for 20,000 sales and 1,096 days without an index. So a
  dimension of 100,000 keys at most is joined on MySQL and MariaDB as its first million rows, a
  `LIMIT` in its `SELECT` (`Dim::cut`, `RemoteQuery::join_limits`); at 1,000,000 keys it was four times
  slower than the lookups or worse, so a larger one is joined as before. And where the keys make up to
  200,000 groups of 20 sales or more, the fact is grouped by them and the dimensions related here, no
  longer 10,000 (`splits`). A key without an index needs no reason in the note any more.
  Visuals before and after: [benchmarks-log.md](benchmarks-log.md#directquery-measure-filters-two-facts-and-joins-2026-12-23).
  Tests: `mysql_filters_on_values_are_applied_to_the_groups_at_the_source` (every join cut),
  `groups_are_filtered_sorted_and_cut`, `dimensions_are_read_whole_while_the_groups_stay_few`; the
  answers of both real servers equal to the tables imported.
- **Not done.** Writing a small dimension's column as a `CASE` over lists of the fact's keys spares the
  join altogether, but took 5.4 s where the cut join takes 5.4. MySQL itself was not run.

### G347. The columns of a query TABLE by their table's name (2026-12-23, closed 2026-12-23)

- **What.** In a query with `DEFINE TABLE T = …` and no visual shape, `dax.evaluate` names the result's
  columns `[c]` where Learn's page of virtual tables shows `T[c]`, and `T[c]` in a later expression is
  refused as an unknown column (`[c]` works); a `COLUMN` defined on such a table is refused too. A
  table with a visual shape has all three since G318, except as the argument of `SUM`, `SUMMARIZE`,
  `VALUES` and the other functions that take a column. Renaming a model column does not follow it into
  the clause of a shape (`GROUP [Year]`) whose table takes the name from the model.
- **Found by.** Writing the tests of G318.
- **Done (2026-12-23, branch `claude/g347-query-tables`).** A query's table, with or without a visual
  shape, is one more table of the evaluation, with columns of its own and no relationship
  (`crates/engine/src/preview_eval_query_tables.rs`; Learn, *Virtual Table*, "lineage of its own";
  the engine's verdicts `keyword-names-001` to `-013` of the check corpus take `SUM(T[c])`): the result
  says `T[c]`, every function that takes a column takes it, filters and context transition reach it, a
  `COLUMN` can be defined on it. Its texts are held in one spelling, as a column's are. Named like a model
  table, it hides that one; a query that would then need the model's (a measure of the model that reads it,
  a definition before it) is refused. The recorded queries agree as before; random queries over such
  tables (6,000 more on 2026-12-23) agree with and without the storage engine, and with the model's own
  columns. Finding and renaming a model column in an editor follows it into the query's tables, from
  one to the next, the clause of a visual shape and its calculations, and leaves alone a column the query
  names itself (`crates/dax/src/query_tables.rs`). Tests, each seen failing without its change:
  `a_query_table_is_read_by_its_columns`, `the_columns_of_a_shaped_table_are_aggregated`,
  `a_query_table_hides_the_model_table_of_its_name`, `a_querys_own_tables_answer_as_the_general_evaluator`,
  `a_renamed_column_is_followed_into_the_querys_tables`, `a_table_the_query_hides_is_renamed_before_it_only`.
  What is left is [G404](../gaps-open.md#g404-a-querys-own-tables-what-is-left-2026-12-23).
- **Effort.** S–M. **Priority.** P3.
### G323. Two keys of one double are refused when a PBIX is saved (2026-12-23, closed 2026-12-23)

Found by [G286](../gaps-open.md#g286-whole-numbers-past-253-are-doubles-in-queries-2026-12-23)'s random comparison.

- **Gap.** `file.save_as` to a PBIX checks that the "one" side of a relationship is unique on doubles
  (`key_of`, `crates/pbix/src/structural.rs`): identifiers 1152921504606846977 and …978 are "duplicate
  values", and the save is refused. `cell_key` (`crates/engine/src/pbix_struct.rs`), which matches the
  stored rows of a calculated table with those computed again, takes such rows for one another. The check
  made when a relationship is edited (`relationship_set::check_unique`) tells them apart.
- **Want.** The key of the evaluator: a whole number no double holds is its own (`Key::of`,
  `crates/engine/src/preview_store.rs`). Then `a_saved_and_reopened_model_answers_as_before` can draw
  neighbouring identifiers (`near` in `preview_eval_same_tests.rs`, 1,024 there for now).
- **Effort.** S.
- **Done (2026-12-23, branch `claude/g323-long-keys`).** `key_of` and `cell_key` hold a whole number no
  double holds as itself. Such a model saves to a PBIX and answers the same queries once opened again, whole or
  by ranges; a key that is there twice is still refused. A data column added to a stored table finds the rows
  of such keys, where it gave a row the value of its neighbour; a column that stores doubles is still
  matched as doubles. Tests, each seen failing on the code before:
  `a_saved_and_reopened_model_answers_as_before`, whose identifiers are now neighbours,
  `one_side_must_be_unique`, `data_column_added_to_an_import_table_is_read_from_its_query`.


### G324. Visual calculations hold whole numbers as doubles (2026-12-23, closed 2026-12-23)

- **Gap.** `preview_viscalc.rs` has a value type of its own (`V::Num(f64)`), and finds the members of an
  axis by that number's text: in a visual with a visual calculation, two identifiers of 19 digits with one
  double are one member, and a calculation over whole numbers past 2^53 loses their last digits. Read in the
  code, not tried.
- **Want.** The same whole-number case as [G286](../gaps-open.md#g286-whole-numbers-past-253-are-doubles-in-queries-2026-12-23).
- **Effort.** S to M.

## P3
- **Done (2026-12-23, branch `claude/g323-long-keys`).** `preview_viscalc.rs` has the evaluator's `V::Whole`
  ([visual-calculations.md](../formats/visual-calculations.md#whole-numbers-past-253-2026-12-23-g324)): members,
  comparisons, sorts, ranks, lookups, texts, arithmetic, sums and averages. Tests, each seen failing on the code
  before (151 of 240 random calculations differed): `members_that_share_their_double_are_kept_apart` and
  `calculations_on_whole_numbers_are_the_measures_in_dax`, which compares random calculations with the same
  measures written in DAX. Two older defects found beside it:
  [G378](#g378-two-functions-of-visual-calculations-give-a-wrong-number-2026-12-23-closed-2026-12-24).

### G369. A setting written with another spelling of its value is not found (2026-12-23)

Found while listing the places where a text stands for a value (G293). Read in the code, not seen in a
report: Desktop writes the value as the model stores it, so only files written by hand or a changed
source give two spellings.

- **Gap.** These compare a value kept in the report or the model with the model's values by exact
  text, where the engine takes `NORD` and `Nord` for one:
  - setting or clearing the colour of `Nord` when the file's selector says `NORD` adds a second entry or
    leaves the first (`same_literal` in `crates/engine/src/visual_series.rs`, `Lit::same` for value
    styles);
  - a Sankey's node colour named `NORD` is not drawn on the node `Nord` (`node_colors` in
    `crates/engine/src/chart_pack.rs`, `crates/render/src/chart_pack/sankey.rs`);
  - the Data groups dialog shows `Nord` as not grouped when the group's expression lists `NORD`
    (`crates/ui/src/group_dialog.rs`).
- **Want.** `TextIdentity` in each, or the value respelled as the model's before it is compared.
- **Effort.** S.
- **Done (2026-12-23, branch `claude/g369-spellings`).** Each place takes for one value what the model
  stores as one (`TextIdentity`, `TextStorage`):
  - per-value formats (colours, labels, any entry with a selector) and value styles edit the entry of the
    value whatever its spelling; the entry of the very text first, and no other spelling keeps the property.
    Property values (a title's text) are still compared exactly;
  - a Sankey's node colours, an organization chart's toggled nodes (drawn and clicked), the emphasized series of
    a line chart and the choice of BIcraft's slicer: `spell` in `crates/render/src/chart_pack.rs`. Their
    TypeScript, which Power BI does not tell the model's language, takes the very text, else the same one up to
    the case of ASCII letters (`respelled`). The Sankey's needs nothing: Power BI matches its selectors;
  - the Data groups dialog; `column.group` and Group data, which knew ASCII case only (`École` and `école`
    went into two groups in French, `ILIK` and `ilik` were refused in Turkish);
  - the members a matrix has expanded, the class a key influencers visual analyses, a Gantt's reader state, the
    swatches of the Format pane.
- **Read and right already.** Slicer defaults, bookmarks' selections and filters, roles, field parameters.
  Conditional formats by rule compare numbers only, and there is no sort by a list of values.
- **Left.** [G420](#g420-values-compared-by-exact-text-where-two-columns-or-a-rule-meet-2026-12-23).
- **Tests**, each seen failing with its fix undone: `a_colour_is_edited_whatever_the_spelling_of_its_value`,
  `two_spellings_of_one_value_in_a_file`, `the_authors_colour_is_found_by_another_spelling`,
  `a_group_lists_a_value_once_whatever_its_spelling`,
  `a_matrixs_saved_member_is_the_datas_whatever_its_spelling`, `members_of_a_parent_spelled_twice_share_its_node`,
  `a_node_is_toggled_whatever_the_spelling_of_its_id`, `planted_class_influencer_ranks_first`,
  `the_readers_expand_collapse_hides_and_shows_a_categorys_tasks_in_the_view_only`,
  `the_packaged_slicer_runs_under_node` and the golden drawings of the chart and table packs (engine);
  `a_value_an_option_names_is_spelled_as_the_rows`, `the_packs_slicer_ticks_a_value_by_the_models_language`
  (render); `a_member_of_another_spelling_is_grouped`, `the_data_colours_rows_follow_the_fields` (ui).

### G370. A Data view test looks for a label the app no longer has (2026-12-23)

- **Gap.** `a_previews_texts_sort_in_the_models_language` (`crates/ui/src/tests/data_view_tests.rs`) fails on every
  run: it clicks `Preview query Words`, and G84 renamed that control `{name}, preview the query` while G253 was
  adding the test. The two merges met on `next` without a conflict. Nothing says the sort itself is wrong.
- **Want.** The test clicks the control by its present name, `Words, preview the query`.
- **Where.** The test above; the label is in `crates/ui/src/data_view.rs`.
- **Effort.** S.
- **Done (2026-12-23).** The merge of the tree this lot builds on had the present name already: the test
  passes, and no change was needed.

### G373. The answer window's numbers cannot be read in dark mode (2026-12-23)

- **Gap.** The window that shows a read command's answer (`crates/ui/src/answer.rs`) writes numbers and
  yes/no values, and draws the mark of the column it is sorted by, in the token `accent_text`, which is
  the ink for text on an accent fill (slate in light and dark). On the dark theme's cards and canvas
  that is 1.0:1 and 1.3:1, where 4.5:1 is the rule. Found on 2026-12-23 from a screenshot of another list that
  used the same mark; read in the code, not yet seen in that window.
- **Want.** `text` (or `accent_ink`) in `value_text`, the grid's cells and its sort mark, and a contrast
  test that opens an answer with a table (`crates/ui/src/tests/contrast_ui_tests.rs`).
- **Effort.** S.
- **Done (2026-12-23, branch `claude/g369-spellings`).** All three in `text`. The "Update model" lenses of
  the DAX query view had the same ink on their cards, and take `text` too; the token's other uses are on accent
  fills. Tests, seen failing without the change: `an_answer_meets_its_contrast_in_every_theme`,
  `the_lenses_of_a_query_meet_their_contrast_in_every_theme`.
### G267. A frame can wait for the allocator on Linux (2026-12-23, closed 2026-12-23)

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
- **Done (2026-12-23).** The other dialogs hold their state by reference as the Power Query editor does:
  Get data, Enter data, Import and Export translations, Groups, Value styles, Customize theme, Data
  source settings and the rest are drawn from what they hold, not from a copy made each frame
  (`a_frame_copies_no_dialogs_state`). What it saves was not measured.
- **Effort.** S to M.
- **Closed (2026-12-23**, branch `claude/g70-long-run`). The wait is seen now, call by call: the window
  freed what other threads had made, and the C library gave it those pieces back for its own lists, which
  then grew under the other thread's lock. In the desktop app over 1,000,000 rows the slowest frame was
  476 to 513 ms in three runs of three; 9 to 14 ms since the window frees none of it
  (`crates/ui/src/discard.rs`; [ui-perf.md](ui-perf.md#long-runs-of-the-running-app-2026-12-23-linux)). No other
  allocator was needed. Tests: `a_value_is_freed_once_unused_and_on_another_thread`,
  `the_window_works_on_its_copy_of_an_answer`, `the_window_lets_go_of_replaced_snapshots`,
  `a_covered_window_lets_go_of_replaced_snapshots`, each seen failing with its part taken out. No test
  counts what a frame copies. The numbers are of Linux; Windows and macOS were not run.

### G32. Report-derived aggregations (2026-10-24, closed 2026-12-23)

- **Status.** On 2026-10-24 (branch `feat/report-aggregations`, `docs/dev/storage-engine.md`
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
- **Measured** (`docs/history/benchmarks-log.md`, "With and without report-derived aggregations"): the cold
  median is about 2 times as fast with them at 1 M, 4 times at 10 M and 9 times at 50 M and
  100 M; start and warm unchanged (within run-to-run noise); aggregations 14–18 % of the fact's
  rows. A real project (local only, small
  fact, aggregations forced): every visual's data identical with and without.
- **2026-12-01** (branch `perf/g31-g32`, `docs/dev/storage-engine.md` "Aggregations" and "Kept
  between sessions"): distinct counts of a fact column under filters or groupings on other
  tables are answered from per-row bitmaps of the column's codes (`DISTINCTCOUNT`, a PBIR
  `Count`, `COUNTROWS(SUMMARIZECOLUMNS(T[c], "n", …))` under `CALCULATETABLE` filters); sums are
  kept in 64 bits when they fit and counts only when they differ (half the memory); the plan
  keeps to a byte budget (1 GiB, or a quarter of the session's memory budget), so the job and
  `dax.aggregations {build}` build the same plan; the aggregations are kept between sessions in
  a per-user cache folder, keyed by the data's identity, the model's structure and BIcraft's
  version, read back as hostile input (`BICRAFT_AGG_CACHE`, `BICRAFT_AGG_CACHE_MAX_MB`); a
  successful `model.refresh` starts their jobs at once (`BICRAFT_AGG_EAGER=0` turns it off).
  Measured at 10 M (`docs/history/benchmarks-log.md`, "Distinct counts, compact and kept aggregations"):
  98 of 98 scans answered (90 before), memory 69.6 MB (139.3 MB), Q07 cold 41.0 → 3.0 ms, Q18
  16.5 → 2.6 ms, a second session reads them back (1.2–1.5 s) instead of building (2.5 s).
  Tests: off and on equal for the distinct shapes, kept files reused, a damaged or truncated
  file and another identity or structure rebuilt, the eager job after a refresh.
- **2026-12-02** (branch `perf/g32-more-aggs`, `docs/dev/storage-engine.md` "Aggregations"):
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
  measure, kept files read back with both. Measured at 10 M (`docs/history/benchmarks-log.md`, "Spread
  measures from aggregations"): `MEDIAN`, `STDEV`, `VAR` of the quantity by region, by category
  × year and under a category filter, cold 6–22 ms without aggregations, under 1 ms with them
  (shared machine).
- **2026-12-23, at 100 M rows and on Linux** (branch `claude/g31-cold-grouped-scans`, `docs/history/benchmarks-log.md`
  "Aggregations at 100 M rows and on Linux"): the bench with and without aggregations, three rounds in
  turn on a Linux machine of 4 threads. The same answers, 22 of 22, at 10 M and 100 M rows. At 100 M the plan
  keeps within its byte budget with 11 aggregations of 4.1 M rows in all, 282 MB (1.3 GB for the 2026-10-24
  plan), built in 21.5 s; 86 of the bench's 90 scans are answered by them; the cold median of the 22 queries
  goes from 55.9 to 0.65 ms and the peak memory from 2.10 to 2.90 GB.
- **What stays on the fact, by design.** Real-number sums the scan computes in row order (compensated
  sums, a column of many values under a grouping: groups × codes over 2^22): no per-row summary
  gives the same bits (`docs/dev/storage-engine.md`, "What stays on the fact, and why"); so do
  `MEDIAN`, `STDEV`, `VAR` of such columns (the scan has no histogram for them either). Rows per
  code are built only from a dense histogram of the finest grain (groups × codes ≤ 2^22).
- **Effort.** S–M.
- **Depends on.** G31.

### G363. `ISONORAFTER` is not evaluated (2026-12-23, closed 2026-12-23)

- **Gap.** `ISONORAFTER` and `ISAFTER` are known to the validation and refused by the evaluator, so a
  running total written `CALCULATE([Sales], FILTER(ALLSELECTED('Date'[Date]), ISONORAFTER('Date'[Date],
  MAX('Date'[Date]), DESC)))` is refused ("ISONORAFTER() is not supported", seen by running it on
  2026-12-23 while working on G235; `ISAFTER` read in the code only).
- **Want.** Both functions evaluated for any number of (value, bound, order) triples as Microsoft Learn
  describes them, blanks included, checked against the engine's answers; then read off the
  columns' order like a comparison (`preview_eval_once.rs`), so that such a total costs what `<=` does.
- **Done (2026-12-23, branch `claude/dax-functions-left`).** Both are evaluated for any number of pairs, blanks
  first, and read off the columns' order in a condition like a comparison
  ([dax-functions.md](../formats/dax-functions.md#rows-around-the-current-one)); such a total costs about what
  `<=` does ([benchmarks-log.md](benchmarks-log.md#running-totals-by-isonorafter-2026-12-23)). Their answers are not
  compared with the engine's: [G442](../gaps-open.md#g442-dax-functions-still-refused-2026-12-23) keeps that.
### G457. A large whole number of a query's own table is rounded in a visual's cell (2026-12-23, closed 2026-12-24)

- **Gap.** Over a table of the query, `SUMX(VALUES(T[k]), CALCULATE(MAX(T[q])))` beside another measure gives the
  nearest double of a whole number past 2^53: 9,007,199,254,740,992 for 9,007,199,254,740,993, which the general
  evaluator gives. One row in `Sales` is enough:

  ```dax
  DEFINE TABLE T = SELECTCOLUMNS(Sales, "k", Sales[Prod], "g", Sales[Tag], "q", Sales[Qty],
      "a", Sales[Amount], "w", Sales[Weight], "Units", Sales[Qty] + 1)
  EVALUATE SUMMARIZECOLUMNS(T[k], "v0", AVERAGE(T[q]), "v1", SUMX(VALUES(T[k]), CALCULATE(MAX(T[q]))))
      ORDER BY T[k]
  ```
- **Evidence.** `a_querys_own_tables_answer_as_the_general_evaluator`
  (`crates/engine/src/preview_eval_same_tests.rs`) fails at its first model and query (seed 54984729), with the loading
  lot (G236, G261) and without it (`cd8cda72`). The test compiles since that commit only: G347 wrote it before the
  whole numbers of G286 and G324 were merged. Of 60 other models (`BICRAFT_FUZZ_SEED` 55050240 to 55050299,
  `BICRAFT_FUZZ_CASES=12`) 57 pass, 55050255 and 55050264 round such a number too, and on 55050245 the reduction of
  what was found overflows in a function of the tests (`Codes::pack_with`), which hides the query.
- **Want.** The fast path keeps whole numbers as the others do since G286, or leaves the query to the general
  evaluator; then the test run whole. Which path answers was not looked for: it is the first way the test
  tries, with the session's kept results (`Way::Warm`).
- **Done (2026-12-24, branch `claude/merge-view-lots`).** The test passes on the merged tree `lead-merge-1224a`,
  and with the lots merged after it all 60 of these models pass, 55050245 included. Which of the merged
  lots mended it was not looked for.
- **Effort.** S. **Priority.** P2.

### G475. Checks that fail on the merged tree of 2026-12-23 (2026-12-23, closed 2026-12-24)

- **What.** `cargo clippy -D warnings` (Rust 1.97.0) refuses the `drop` of a closure in
  `apps/bicraft-cli/tests/cli.rs:70` and `crates/vertipaq/tests/large.rs:1197` (`drop_non_drop`), and
  `cargo xtask temp-dirs` a second direct `temp_dir` in `xtask/src/deploy/controller_smoke.rs:834` (since G432):
  each stops the gate. Out of the gate, `cargo xtask doc-commands` (G476) finds 1,794 problems that are none: it
  reads the parameters from `list_commands`, which answers briefly since G46. With `{"detail": true}` in
  `registry` (`xtask/src/doc_commands/mod.rs`) it finds none (tried 2026-12-24, 2,535 mentions).
- **Done (2026-12-24, branch `claude/merge-view-lots`).** The rest of what was seen on `lead-merge-1223f`:
  `a_querys_own_tables_answer_as_the_general_evaluator`
  ([G457](#g457-a-large-whole-number-of-a-querys-own-table-is-rounded-in-a-visuals-cell-2026-12-23-closed-2026-12-24)),
  `the_rust_layouts_match_the_golden_file` and `the_packaged_visuals_run_under_node` pass on `lead-merge-1224a`;
  the lints of `crates/render/src/canvas.rs` and `crates/engine/src/render.rs` are gone.
- **Done (2026-12-24, branch `claude/newer-rust`).** The tree passes with the pinned Rust 1.99.1 and with 1.100.1,
  the latest stable ([ci.md](ci.md#the-next-rust-2026-12-24)): format, clippy, 8,688 tests, doctests, fuzz targets
  on Linux, clippy for Windows and macOS, the check of the browser app. The two closures' `drop` are gone, and the one
  line 1.100.1 refused (`needless_bool` in `crates/engine/src/preview_columns.rs`). `temp-dirs`, the schemas' test and
  the one of six weeks of refreshes were already corrected by the lots merged before. `doc-commands`, which
  already asked for the whole list, still found five problems that were none: a parameter read apart
  from the others is now tried with a value, and the examples of `merge` have their branch and files. The calendar's golden
  answers follow G586, 22 lines. What is left is in
  [G616](../gaps-open.md#g616-the-next-rust-and-the-dependencies-what-is-left-2026-12-24).
- **Effort.** S. **Priority.** P2.

### G454. Clippy of Rust 1.97 refuses three lines (2026-12-23, closed 2026-12-24)

- **What.** `cargo clippy -D warnings` with Rust 1.97.0 stopped at `crates/render/src/canvas.rs`
  (`light > 0.9 || light < 0.1`, `manual_range_contains`) and at two `drop(run)` of a closure in the tests of
  `crates/engine/src/render.rs` (`drop_non_drop`). No effect on a build or a drawing.
- **Done (2026-12-24, branch `claude/merge-view-lots`).** `!(0.1..=0.9).contains(&light)`; the two drops, which did
  nothing, are gone. The same lint in other crates' tests is in
  [G475](#g475-checks-that-fail-on-the-merged-tree-of-2026-12-23-2026-12-23-closed-2026-12-24).

### G430. The PDF export draws a picture of each page it does not keep (2026-12-23)

- **Gap.** Exporting or printing to PDF records each page as vector operations and, beside them, draws the
  same page in pixels at twice its size (`scale`, 2 by default). The pixels are used only for a page or a
  visual with more operations than a canvas records (`Canvas::take_ops`, `crates/render/src/canvas.rs`);
  otherwise they are thrown away.
- **Evidence.** Instructions counted by callgrind in a test build, a page of 1280 × 720 with four visuals: 62
  % of `report.export_pdf` is `Pixmap::draw_pixmap`, one layer composed over another. Not measured in a
  release build.
- **Want.** Under a `VectorScope`, record first and draw in pixels only what went past the limit (the limit is
  known when the recording ends, so that visual is drawn a second time).
- **Where.** `crates/render/src/canvas.rs` (`Canvas::draw`, `take_ops`), `pdf_inner` in
  `crates/render/src/lib.rs`.
- **Effort.** M: in high contrast a text's colour is chosen from the pixels under it (`contrast_text`).
- **Done (2026-12-24, branch `claude/exports-opened-elsewhere`).** A page is recorded without painting
  (`canvas::RecordOnly`, `record_page` in `crates/render/src/lib.rs`) and drawn again, painted, only when a canvas passed
  its operations; in high contrast it is painted as before. The bytes of a six-visual synthetic report are the same
  before and after.
### G378. Two functions of visual calculations give a wrong number (2026-12-23, closed 2026-12-24)

Found by the random comparison of G324; both were there before it.

- **Gap.** In `crates/engine/src/preview_viscalc.rs`:
  - `MAXX` gives the number of distinct values, not the largest: `call` takes the `X` off the name with
    `trim_end_matches('X')`, which leaves `MA`, and `aggregate` counts what it does not know.
    `MAXX(WINDOW(1, ABS, -1, ABS), [Id])` over three members is 3.
  - `SIGN` of 0 is 1 (`f64::signum`); the evaluator gives 0.
  - To check in Desktop: `ROUND` and `MOD` of a blank are blank here, 0 in the evaluator.
- **Want.** The evaluator's answers; `MAXX` in `calculations_on_whole_numbers_are_the_measures_in_dax`
  (`preview_viscalc_whole_tests.rs`), which leaves it out.
- **Effort.** S.
- **Done (2026-12-24, branch `claude/wrong-answers-left`).** The scalar functions, the conversions to text and to true or false, and the
  comparisons of visual calculations are the evaluator's own functions now (`general::of_numbers`, `truth`,
  `text_of`, `compares`), so the two cannot part again. The comparison of every function with the same measure
  found, beside `MAXX` and `SIGN`: `ROUND` and `MOD` of a blank (0), `SQRT` (0) and `EXP` (1) of a blank, a blank
  beside a number in `MIN` and `MAX` (0), `SWITCH` that took a blank for 0, `COUNT` and `COUNTX` that left out
  texts, `[a] / 0` that counted as a blank in a condition, two blanks joined by `&`, `True` for `TRUE`, more than 15
  digits in a text, `==` of an empty text and a blank; and values given where the evaluator refuses: a square
  root or a logarithm outside its domain, a power that is no number, the iterators of truth values, a truth value or a
  text compared with a number. The rules are in
  [visual-calculations.md](../formats/visual-calculations.md#the-evaluators-rules-2026-12-24-g378); what is left is in
  [G544](../gaps-open.md#g544-visual-calculations-beside-measures-what-is-left-2026-12-24).

### G458. `ALLSELECTED` of several columns lists what is not selected (2026-12-23, closed 2026-12-24)

Found by the review of [G285](../gaps-open.md#g285-every-fast-path-gives-the-general-evaluators-answer-2026-12-23); it was there in 0.13.0.

- **Gap.** As a table, `ALLSELECTED(Cal[Month], Cal[Year])` gives every combination of the two columns, as `ALL` does,
  whatever the visual or the query selects; of one column, or of a table, it gives the selected ones. Under
  `Cal[Month] <= 2`, `COUNTROWS(ALLSELECTED(Cal[Month], Cal[Year]))` is 5 over a calendar of three months, one of them in two
  years, with a blank row for unmatched dates: the third month is counted. `RANKX(ALLSELECTED(Cal[Month], Cal[Year]), …)` ranks among
  all of them. As a filter argument of `CALCULATE` it restores the selection.
- **Want.** The combinations the outer filters leave, 4 here: the function's page gives it one or several columns, and one
  rule for them all ([ALLSELECTED](https://learn.microsoft.com/dax/allselected-function-dax)).
- **How.** In `table_call` (`crates/engine/src/preview_eval.rs`), the branch that reads `self.outer` takes one argument;
  several are the visible combinations of `Engine::combos_table` in that context. The random comparison ranks among such a
  table already, but every way gives the same wrong rows: a named test has to say the right ones.
- **Effort.** S. **Priority.** P2.
- **Done (2026-12-24, branch `claude/wrong-answers-left`).** Several columns give the existing combinations the outer filters leave
  (`Engine::allselected_cols`, `crates/engine/src/preview_eval_window.rs`), which is also the relation a window
  function without one defaults to. Of its relatives, `ALLSELECTED` of a
  table left out the blank row the filters keep, which `ALL` and its columns have; `ALLNOBLANKROW` of columns left out the table's own blanks
  with the blank row of unmatched rows, which alone it leaves out
  ([ALLNOBLANKROW](https://learn.microsoft.com/dax/allnoblankrow-function-dax)); `REMOVEFILTERS` and
  `ALLCROSSFILTERED` gave a table, which they are not; columns of two tables were read by one's rows. `ALL`,
  `ALLEXCEPT` and `REMOVEFILTERS` as filter arguments were right with one, several and all columns.
  Left: [G545](../gaps-open.md#g545-two-readings-of-the-all-functions-not-observed-2026-12-24).

### G452. Renaming a grouped column leaves its groups' definition with the old name (2026-12-23, closed 2026-12-24)

- **What.** `column.rename` on a column that has groups or bins rewrites the DAX of the group columns, but
  not their `GroupingMetadata` extended property nor their `GroupingDesignState` annotation, which still
  name the old column (seen on the synthetic model of `groups_tests.rs`: `Product` renamed `Item`,
  `Product (groups)` still groups `Product`). Edit groups then starts from a column that is not there. A
  rename of the table must be checked too: both name it (`Entity`). Found while closing the renames of
  [G75](../gaps-open.md#g75-groups-and-bins-left-2026-11-19), not fixed there.
- **Where.** `crates/engine/src/rename_refs.rs` (`follow`: it walks `variations`, `alternateOf` and
  `relatedColumnDetails` only); the annotation is JSON text whose sources are aliases.
- **Effort.** S.
- **Done (2026-12-24, branch `claude/wrong-answers-left`).** `rename_refs.rs` follows both, of lists, bins of a size and numbers of bins, after a
  rename of the column, of the table and of both. A model whose every definition names one column (sort by, hierarchy
  levels, variations, related columns, calendars, relationships, aggregations, perspectives, translations,
  linguistic metadata, roles, field parameters, calculated tables, groups, DAX of each kind) is renamed and
  saved in `tests/model/renames_tests.rs`: the old names must be nowhere. It found one more: **the columns a role hides
  (`columnPermissions`) kept the old name, so a renamed column was no longer hidden.**
### G570. Time functions on the calendars companies use (2026-12-24, closed 2026-12-24)

- **What.** The time functions had been checked with the engine on whole calendar years only. They are now
  compared with rows a separate program makes from the reference: retail years of 52 and 53 weeks (4-5-4 and
  4-4-5) and ISO weeks with their calendars, a year ending with each month, April years over a date table that starts and stops inside
  a month with facts on both sides, working days with a month missing and a time of day, several moments a day,
  an inactive relationship, months sorted by number, the automatic date table; in en-US, fr-FR, ar-SA and th-TH.
  By total, year, month, week and day, without the storage engine, with it and with each fast path off; then a matrix
  with its totals, a line by day and 24 relative date slicers on two days each.
- **Found and corrected.** A column with several moments a day kept the first of each day in every period (a month to
  date of 385 rows had 138); a closing balance over it read one moment. Year ends written `Aug 31`,
  `5 juin` or `2020-08-31` were refused. `3/6` was read as June 3 in `ja-JP` and without a culture.
- **Nothing to correct** in the 52 and 53-week calendars, the cut and holed tables, the visuals and the slicers.
- **Readings and what is left to Desktop:** [dax-functions.md](../formats/dax-functions.md#odd-calendars),
  [G571](../gaps-open.md#g571-time-functions-what-only-desktop-can-settle-2026-12-24).
- **Where.** `crates/engine/tests/odd_calendars/`, `crates/engine/src/preview_eval_odd_calendars_tests.rs`.
### G462. Own visuals cut long data without a word (2026-12-23, closed 2026-12-24)

Found by the review of the drawing since 0.13.0 (`claude/review-render-ui`); the renderer and the packaged visuals
do the same, so no comparison of the two shows it.

- **Gap.** Past its limit a visual leaves data out and its figures are of what is left: a Waterfall+ past 200
  bars gives a total of the first ones (199 for 300 bars of 1), a Marimekko past 20 series shares that add up to the
  20 kept (5 % for 4 %), a Line / Area+ in 100 % mode past 12 series the same, a calendar reads its first
  4,000 rows. Nothing on the visual says so.
- **Want.** The total and the shares of all the data, or an "Other" that holds the rest; and a line on the visual
  when something is not drawn, as pies say their negative values. In the Rust and the TypeScript together.
- **Where.** `crates/render/src/chart_pack/` and `crates/engine/src/chart_pack/` (`waterfall`, `mekko`, `linearea`,
  `calendar`).
- **Done (2026-12-24, branch `claude/nothing-cut-silently`).** A total or a share is of all the rows given: what has no
  bar, column or series of its own is added up in an Other (Waterfall+, Marimekko, stacked and 100 % Line / Area+,
  Scatter+). BIcraft's own visuals are given 30,000 rows instead of 1,000. What is not drawn is counted on a line under
  the drawing, the same from Rust and TypeScript, in the seven languages, and in `report.render`'s note: also for the
  box plot, histogram, bullet, dumbbell, Sankey, Venn, org chart, Gauge / KPI+, card, slicer, matrix and Spec visual. The
  built-in charts say their series past 60 and a matrix its columns past the limit, in the app and the HTML viewer. Every
  limit is in [drawing-limits.md](drawing-limits.md); those left silent are in
  [G546](../gaps-open.md#g546-limits-still-without-a-word-2026-12-24), the clicks in [G547](#g547-a-click-on-a-mark-of-many-rows-2026-12-24-closed-2026-12-31).
- **Joined (2026-12-24, branch `claude/merge-visuals-lots`)** with `claude/templates-any-data`
  ([G534](../gaps-open.md#g534-own-visuals-and-templates-with-any-data-2026-12-24)), which had written the same line another way:
  one mechanism is kept (`cuts.rs`, `cuts.ts`), which also says why a visual draws nothing.
- **Effort.** S each.

### G484. Readers held to model roles get an error past 2,000,000 rows (2026-12-24, closed 2026-12-24)

- **Gap.** Found while playing fifty readers on 3,000,000 rows (`cargo xtask readers`): a reader held to a role
  whose filter reaches a table of more than 2,000,000 rows, itself or through a relationship, gets "View as: table
  '…' has more than 2,000,000 rows (preview limit)" in every visual that reads it (`RLS_TABLE_ROWS`,
  `crates/engine/src/preview_rls.rs`), and the server starts without saying that these readers will see nothing.
  The same report answers a reader without a role.
- **Why the limit.** A role's filter is evaluated row by row on its own table (`row_filter`,
  `crates/engine/src/preview_eval_rls.rs`), slow on a large one. The tables a relationship carries the
  filter to are read by their keys only and need no such limit, and they are the usual case: a filter on a small
  dimension.
- **Want.** The limit on the table the filter is written on only, or a filter over one column evaluated
  once for each of its values; what a state then holds on a large fact measured (its filtered columns are copies,
  G65). Until then, a warning when the server opens a file whose roles cannot be applied.
- **Where.** `crates/engine/src/preview_rls.rs` (`compute`), `preview_eval_rls.rs`.
- **Effort.** S.
- **Done (2026-12-24, branch `claude/roles-on-large-tables`).** No limit is left. A filter is evaluated once per value of the
  columns it reads or by blocks of rows, a relationship crossed by one scan, the rows kept held as one bit each and the
  columns filtered once, still compressed, so that every fast path reads them
  ([storage-engine.md](storage-engine.md#rows-the-roles-keep-preview_eval_rlsrs-2026-12-24-g484)). Checked against the filter
  evaluated in each row on random models, and on three models of up to 30,000,000 rows against the same model without the
  hidden rows. A reader whose roles cannot be applied is told once, in the banner of the report; the server's log says it
  when the file is opened. `elapsed_ms` is no longer given to readers held to roles.
  Left: [G606](../gaps-open.md#g606-readers-held-to-roles-on-large-tables-what-is-left-2026-12-24).
### G541. Measures nested more than 24 deep are not evaluated (2026-12-24, closed 2026-12-24)

- **What.** A visual or a query whose measure calls others more than 24 levels down fails with "measure
  references nest too deeply" (`MAX_MEASURE_DEPTH`, `crates/engine/src/preview_eval.rs`). Such a model
  opens, validates and saves; only its values are missing.
- **Found.** On the widest model of G540, whose measures nest 40 deep. Each level also takes several of the
  160 levels an expression may nest (`MAX_EXPR_DEPTH`), so the first limit is not the only one to move.
- **Left.** Raise both once the stack a level takes is measured in a test build and in the threads that
  evaluate visuals, or evaluate a chain of measures from its deepest one up.
- **To settle with the engine.** How deep Analysis Services lets measures nest.
- **Effort.** S to M.
- **Why 24.** The evaluator calls itself for each level, and a level takes stack: 24 measures and 160 levels of
  expression were what a thread of 2 MiB held for sure.
- **Done (2026-12-24, branch `claude/deep-measures`).** An evaluation starts with 4 MiB of stack at least and goes on
  in another 16 MiB when little is left, 16 times at most, counted in its memory
  (`crates/engine/src/preview_eval_stack.rs`). 4,096 measures may nest. From four measures down, a value is
  kept by what its filter context holds, so a measure read by many paths through `CALCULATE`, an iterator or a
  calculation item is evaluated once for the same filters (`preview_eval_shared.rs`): 20 levels that iterated
  `ALL(T[g])` ran past 30 s, 1,000 take under 0.1 s. The number type of a measure is told at any depth (a whole
  number came back as a decimal one past a few levels). Measures that read one another in a circle are refused with
  the path, in values too.
- **Checked.** Twelve ways to nest, at 60, 200 and 1,000 levels, against the same recurrences computed in Rust
  without DAX, in a query, by group and in a visual, on a thread of 1 MiB (`crates/engine/tests/model/deep_tests.rs`).
  Times: [benchmarks-log.md](benchmarks-log.md#measures-nested-deep-2026-12-24). The browser app evaluates nothing itself: its
  server does.
- **Left.** [G608](../gaps-open.md#g608-nesting-still-held-to-a-depth-2026-12-24).
### G515. A number wider than its column loses its first digits in the Data view (2026-12-24, closed 2026-12-24)

- **What.** A number is drawn against the right edge of its cell and cut at the left one, with no sign of it: with
  `Margin = Sales[Amount] * 0.3`, 11.610000000000001 reads `610000000000001` and 7.169999999999999 reads
  `.169999999999999`. Seen in the pictures of `frame_cost_tests.rs`, not corrected.
- **Left.** An ellipsis, or the digits that fit rounded, or a column as wide as its numbers; the whole value stays in the
  tooltip and in the accessible name (not checked).
- **To ask Desktop.** What its Table view shows for a number wider than its column.
- **Where.** `grid` in `crates/ui/src/data_view.rs`.
- **Effort.** S. **Priority.** P2.
- **Closed (2026-12-24, G612's branch).** Such a number keeps its first digits and ends with an ellipsis where only decimals are
  missing, and shows `###` where whole digits or an exponent would be (`cut_number`, `crates/ui/src/data_view.rs`); the pointer shows it
  whole, and the row's description to a screen reader always did. Desktop's own drawing was not observed.

**Closed (2026-12-24, G612's branch).** Such a number keeps its first digits and ends with an ellipsis where only decimals are
missing, and shows `###` where whole digits or an exponent would be (`cut_number`, `crates/ui/src/data_view.rs`); the pointer shows it
whole, and the row's description to a screen reader always did. Desktop's own drawing was not observed.



### G549. A folded sum past 64 bits is cut on MySQL and MariaDB (2026-12-24, closed 2026-12-24)

**Closed (2026-12-24).** The folded sum of a 64-bit column has been left as MySQL's `DECIMAL` since G482 (`wide_sums`), and the
random folded queries sum such columns past 64 bits: run on MySQL 8.0 and 8.4, they give M's numbers.


Found by the comparison of [G285](../gaps-open.md#g285-every-fast-path-gives-the-general-evaluators-answer-2026-12-23).

- **Gap.** `Table.Group` with `List.Sum` of a whole-number column folds into `CAST(SUM(c) AS SIGNED)`
  (`crates/mysql/src/sql.rs`). MariaDB 10.11.14 gives a sum past 64 bits as 9,223,372,036,854,775,807, with a warning and
  no error; M gives the number. DirectQuery visuals read the rows when a sum is at that bound (2026-12-24); a Power Query
  query that groups on its own keeps the cut value. By reading the statement written; no such query was run.
- **Want.** The number, or an error.
- **How.** Refuse an answer at either bound in the connector, or send the sum as a decimal and convert it here.
- **Effort.** S. **Priority.** P3.

### G466. A sum of values past 2^53 is decimal in the cells of a grouping (2026-12-24, closed 2026-12-24)

Found while measuring the slowest queries ([G31](../gaps-open.md#g31-dax-evaluation-speed-on-large-models--fixed-for-the-bench-next-steps-open)):
the comparison `a_querys_own_tables_answer_as_the_general_evaluator` fails on `lead-merge-1223f`, before
any change of that lot (seed 54984729).

- **Gap.** `SUMMARIZECOLUMNS(T[k], "v", SUMX(VALUES(T[k]), CALCULATE(MAX(T[q]))))` over one row whose
  `T[q]` is 9007199254740993 gives 9007199254740992.0; the general evaluator gives 9007199254740993
  ([G286](../gaps-open.md#g286-whole-numbers-past-253-are-doubles-in-queries-2026-12-23)). The two were merged on the same
  day: iterators over tables of values computed for all the cells of a grouping at once (G238), and whole
  numbers past 2^53.
- **Where.** `over_node` in `crates/engine/src/preview_eval_over.rs` folds the values of a cell with
  `iterate_agg` alone, which adds doubles. The row-by-row evaluator, and `weighted` in
  `preview_eval_storage.rs`, first try `whole_iterated`.
- **Want.** The same whole sum there; the test above passes.
- **Done (2026-12-24, branch `claude/merge-speed-lots`).** The defect of [G457](#g457-a-large-whole-number-of-a-querys-own-table-is-rounded-in-a-visuals-cell-2026-12-23-closed-2026-12-24),
  seen again on an older tree: `lead-merge-1224b` has it mended (`Engine::iterate_agg` adds whole numbers as
  such). The test passes from seed 54984729 on the four lots merged there.
- **Effort.** S.
- **Done (2026-12-24, branch `claude/small-faults`).** A number that does not fit keeps its first digits and ends with an ellipsis where only decimals
  are missing, and shows `###` where whole digits or an exponent would be (`cut_number`, `crates/ui/src/data_view.rs`, first
  written on `claude/directquery-more-sources` and taken as it is). Texts and dates were cut too without a sign, and an Arabic or
  Hebrew text lost its first letters: they end with an ellipsis where they are read last (`one_line`). The pointer
  shows what is cut whole; the row's description to a screen reader always held it. The tables of visuals already cut
  with an ellipsis, and the answers of DAX queries too. What Desktop's Table view shows was not observed.

### G513. `redact` refuses a project named without its folder (2026-12-24, closed 2026-12-24)

- **What.** In the project's own folder, `bicraft-cli redact sales.pbip out/sales.pbip` ends with
  "sales.pbip: outside the project's folder" and writes nothing. `./sales.pbip` and an absolute path work, and
  so does a `.pbix`. Found while running the examples of the help.
- **Where.** The list of the project's files in `crates/engine/src/redact.rs`: the folder of `sales.pbip` is the
  empty path, read as `.`, and `./sales.pbip` does not start with it. The same reading may be made of a project
  elsewhere that uses `Path::parent` this way.
- **Effort.** S.
- **Done (2026-12-24, branch `claude/small-faults`).** The `.pbip` is taken from the project's folder, as its other files are. Every subcommand
  that reads a file was run on a project and a `.pbix` named with and without `./`
  (`a_file_is_named_without_its_folder`, `apps/bicraft-cli/tests/misuse/main.rs`): the same answers. One more place
  read the empty folder as none: a report opened by its bare name found no other report beside it for
  cross-report drillthrough (`candidates`, `crates/engine/src/interact_cross.rs`), corrected.

### G564. A search knows the blank by its English word only (2026-12-24, closed 2026-12-24)

- **Gap.** `visual.rows {search}` matches each value's label as the reader sees it, but the label of a blank is always
  "(Blank)": `Labels::of` (`crates/engine/src/visual_rows.rs`) reads `blank` at the top of
  `UiLanguage::snapshot_json`, which holds it under `strings`. A reader who sees "(Vide)" and types `vide` finds
  nothing. Found by a test of what keeps two readers apart ([G485](../gaps-open.md#g485-many-readers-on-one-server-what-is-left-2026-12-24)).
- **Want.** The word of the caller's language. The language must then be part of the key a searched window is kept
  under (`window_key`, `crates/engine/src/preview.rs`), as the answers are shared by a session's callers.
- **Done (2026-12-24, branch `claude/small-faults`).** The search of `visual.rows` and that of `column.values` (the Filters pane) compare the blank's
  name in the caller's language, which is part of the key a searched window is kept under. The English word no longer
  finds it in another language.

### G553. The „ of a German text is drawn too far left in reports (2026-12-24, closed 2026-12-24)

- **Gap.** The four Selawik faces give the glyph `„` (U+201E) a left edge that is not its outline's (360
  units where it is 39, in the regular face): a rasteriser that follows the file moves the mark by the
  difference, a third of its width, over the space before it. Seen in pictures of the German interface, which corrects it as it
  loads the fonts (`crates/render/src/font_mend.rs`).
- **Want.** The same in the renderer's own text, so that a German title with a quotation reads as it
  should in pictures, PDF files and the report page of the app. The files stay as published, so the correction is
  made in memory there too, and the reference pictures with a `„` change.
- **Not seen.** How Chromium and Power BI Desktop draw this glyph of the same font.
- **Where.** `crates/render/src/fonts.rs`.
- **Done (2026-12-24, branch `claude/small-faults`).** The renderer corrects the glyph as it loads a bundled Selawik face
  (`crates/render/src/font_mend.rs`, moved from the app, which uses it from there), so pictures, PDF files and the
  app's pages have it. An installed Selawik is read as its file is.

### G556. A column's width comes from its first rows (2026-12-24, closed 2026-12-24)

- **What.** The natural width of a table's column is measured on its header, its total and the first 201 rows of
  what is drawn (`natural_widths` in `crates/render/src/tables.rs`, `gridTable` in `crates/view/src/page.html`). A
  column of the numbers 1 to 1,200,000 without a total, scrolled to the last of the 1,000 rows the HTML viewer
  has, writes `1…` for 1,000: a number cut, with nothing that says which. Older than 0.14.0; seen while the viewer
  was tried on a table past a million rows. The app measures the window it holds, 1,000 rows from a little above
  the reader's: a longer value past the 201st of them is cut in the same way until the next window.
- **To do.** Measure the longest texts of the rows held (by their number of characters, then the few longest
  drawn), or the rows in view as well as the first ones; the width must not change while the reader scrolls inside
  one window. Files and exports, drawn from the first rows, must stay as they are.
- **Effort.** S.
- **Done (2026-12-24, branch `claude/small-faults`).** The eight cells with the most characters past the 201st row are measured too, in the HTML viewer,
  in the app and in a picture scrolled down (`longest_cells`, `crates/render/src/tables.rs`; `longestCells`,
  `crates/view/src/page.html`), so the columns do not move as the reader scrolls inside a window. Files and exports
  from the first row are as before; a wide matrix's window of columns keeps its own sample.

### G598. Review of the server, the files and the app after the merges of 2026-12-23 and 24 (2026-12-24, closed 2026-12-24)

- **What.** Fifty lots merged in two days: what each merge gave was compared with its two parents, and what
  two lots mean together was looked for where they met (readers, roles and frames, editors' undo, recovery
  journals, interrupted saves, the server's limits, spoken messages, languages).
- **Done (2026-12-24, branch `claude/review-night-server`).** Corrected, each with a test seen failing first:
  - A frame of an embed token was given the addresses of the databases and web sources behind the model, its
    tables' states and the project's path by `model.data_state` (G270), which the frames' own rule leaves
    out. It gets the date the rows were read, as a reader under model roles does.
  - Readers served by the workspace's clean session kept seeing the file as that session had read it, after
    a document view had saved it. They now read the saved file.
  - The rows a document view refreshed or removed in a project reached no other page until something else
    changed.
  - An atomic batch that opened a file and then failed put the steps of two editors back without
    remembering that there were two: the next undo of one took the other's later edits with it.
  - The refusal of a save over a newer file (`file_conflict`) was cut over three lines with runs of spaces.
  - Thirty phrases of the merged lots had no German, Spanish, Japanese, Brazilian Portuguese or Chinese; the
    code pages of Get data were listed as phrases.
- **Looked at, nothing found.** The kept snapshots' key, readers who leave while a visual is evaluated, edits
  recovered from a copy under two editors, a reader's copy opened during a save, the line of waiting reads,
  the exports' and streams' limits, the keyboard in a frame.
- **Left.** About twenty other messages and command descriptions hold runs of spaces inside a sentence (a
  line continuation lost when the text was joined): `crates/engine/src/commands.rs`, `convert.rs`,
  `preview.rs`, `preview_eval_calendar.rs`, `crates/pbix/src/lib.rs`, `crates/dax/src/query.rs`,
  `typecheck.rs`, `typecheck_runtime.rs`, `crates/kusto/src/lib.rs`, `crates/opensearch/src/elastic.rs`,
  `apps/bicraft-cli/src/setup/mod.rs`. The translations are automatic, not read by a speaker.
  `unseen::both_ways_role_over_a_pbix` (`crates/mcp/tests/http_viewer/unseen.rs`) failed once on four cores that
  also built and drew: one of the two answers it compares had passed the preview's time budget. It passed
  with less beside it.
- **Not tried.** Windows, macOS, Firefox and WebKit, Desktop.
- **Where.** `crates/mcp/src/http/readview.rs` (`Revision`), `viewer.rs` (`readers_part`),
  `crates/engine/src/history.rs` (`Tx::whose`), `crates/mcp/tests/http_docviews.rs`.
- **Runs of spaces: done (2026-12-24, branch `claude/small-faults`).** The messages and the descriptions of 22 commands are one text again; a test
  reads every command's (`a_commands_description_is_one_text`, `crates/engine/tests/commands/command_ui_tests.rs`).

### G603. A filter a blank passes loses members over DirectQuery (2026-12-24, closed 2026-12-24)

- **What.** `a_filter_a_blank_passes_keeps_what_the_source_groups_nothing_of`
  (`crates/engine/src/preview_eval_dq_same_tests.rs`) fails on `lead-merge-1224b`: a table of `Prod[Name]`
  filtered by `[Units] <= 4` shows `a` and not `never sold`, whose blank passes the condition. It fails alone
  too, on that tree without the changes of G602 (Linux, Rust 1.97, 2026-12-24).
- **Left.** Find which of the merged lots brought it, and keep the members the source groups nothing of.
- **Where.** `crates/engine/src/preview_eval_dq_same_tests.rs` and what it reads.
- **Effort.** S. **Priority.** P2.
- **Closed (2026-12-24, branch `claude/small-faults`).** The test passes on the last `lead-merge-1224b` (86164016): in the whole
  run of the engine's library tests and five times alone (Linux, Rust 1.97). Nothing was changed for it here, and the commit that
  corrected it was not looked for; the review of the merges (G596) is the last to have touched the test's file.
- **Closed (2026-12-24, branch `claude/review-noon-merges`).** The test passes on the merged tree: what it expects was settled with the
  items without data (G596). Nothing else was changed for it.
- **Done (2026-12-24).** Two lots met: the DirectQuery comparison expected the products without a sale, which a table
  of columns alone leaves out since G355. The source answered as the imported rows do; the test asks for both cases
  ([G596](../gaps-open.md#g596-the-engine-after-a-night-of-merges-2026-12-24)). It passes on `lead-merge-1224b`
  (`086fc9406`), read again for [G620](../gaps-open.md#g620-the-merges-of-the-morning-of-24-december-2026-12-24).

### G434. An OIDC issuer behind a private CA cannot be used (2026-12-23)

- **Gap.** `bicraft-cli serve` fetches an issuer's discovery document, keys and introspection answers
  with the bundled Mozilla roots only. A provider inside a company often has a certificate of the
  company's own CA: its keys cannot be fetched and every token is refused with `issuer keys
  unavailable`. Nothing sets another CA.
- **Evidence.** 2026-12-23, Linux: an issuer on loopback over HTTPS with a certificate of a test CA:
  the start warns `the keys of OIDC issuer … cannot be fetched now`, with `SSL_CERT_FILE` naming
  the CA too, while `curl` given that CA reads the same address.
- **Done** (2026-12-24, branch `claude/project-data-kept-2`; [auth.md](auth.md#oidc),
  [data-sources.md](../formats/data-sources.md#limits)): `ca_file` in an issuer's entry, a PEM file; that issuer's
  discovery, keys and introspection trust its authorities and no other, so an issuer whose keys are on another
  host names that host's authority too. In the Helm charts, `auth.config.ca` or `auth.config.caKey`. For
  `Web.Contents`, OData, SharePoint, HDFS and SDMX, `BICRAFT_WEB_CA_FILE` adds authorities to the bundled roots;
  the databases had their own variable already. The certificate is always checked. Tested against a TLS
  server on loopback signed by an authority of the tests' own, and refused under another authority of the
  same name, before any request is sent.
- **Done** (2026-12-24, branch `claude/own-authority-everywhere`;
  [auth.md](auth.md#an-organizations-own-authority)): one setting for every TLS client, `BICRAFT_CA_FILE`,
  trusted besides the bundled roots and named by the error of a refused certificate. The connectors get it
  from the two places they already took their client from (`reach::http_agent`, `wire::tls`), the others from
  `bicraft_env::authority::http_agent`. A test runs each client against an authority of its own and fails when a
  new client is not in its table. The keys and the introspection of Keycloak 26.8.0 were read over HTTPS
  under the run's own authority (`cargo xtask idp-check`).
- **What is left** is in [G636](../gaps-open.md#g636-a-company-proxy-that-must-be-named-and-the-systems-certificates-2026-12-24).

### G613. A grouping with typed aggregates does not fold (2026-12-24, closed 2026-12-24)

Found while comparing MySQL's zero dates ([G612](../gaps-open.md#g612-directquery-against-the-same-rows-on-the-other-sources-what-is-left-2026-12-24)).

- **What.** `Table.Group(T, {"d"}, {{"n", each Table.RowCount(_), Int64.Type}})` reads the table's rows and groups them here, where
  the same without `Int64.Type` is one `GROUP BY`. Power Query's Group By window writes the type of each aggregate, so the
  groupings people make do not fold. The answers are right; a large table is slow, or past the limit of rows.
- **Where.** `fold_group` in `crates/data/src/m/remote.rs` takes aggregates of two items only.
- **How.** Accept a third item that is a type the source's answer is given (the type M gives the column), and compare by
  `testsupport/folding.rs`, whose groupings have no types today.
- **Effort.** S. **Priority.** P2.
- **Done (2026-12-24, branch `claude/group-by-folded`).** `fold_group` takes the type beside each aggregate. A type changes
  no value in M, so nothing is cast at the source: the SQL is that of the grouping without types, and the type is put on
  the answer's column, in M and as a model loads it (`given` in `crates/data/src/m/remote.rs`, `Untyped` in
  `crates/data/src/m/wire.rs`). It does not fold with a type of another kind than the values, nor with a whole-number or
  currency type on a sum of decimals or doubles, whose last digits are the source's: a load rounds to those or refuses
  a fraction. The steps every window of the editor writes are compared with the same rows imported, folded or not
  ([data-sources.md](../formats/data-sources.md#what-each-window-of-the-editor-folds)). What does not fold is
  [G660](../gaps-open.md#g660-steps-of-the-editors-windows-that-do-not-fold-2026-12-24).

### G662. Measures that name two others are looked through without end (2026-12-24, closed 2026-12-24)

- **What.** `measures_in_one_context_nest_a_thousand_deep` (`crates/engine/tests/model/deep_tests.rs`) does not finish: stopped after 9
  minutes on 4 cores, though a query has 30 seconds. The three other tests of that kind pass in 4 seconds together.
- **Why.** `Engine::empty` (`crates/engine/src/preview_eval_held.rs`), which tells what an expression is where no row shows, follows each
  measure named into its text and keeps nothing: when a measure names the two before it, the work grows as Fibonacci's numbers with
  the levels. It does not look at the query's time either. Seen in the stack of the test, three times out of three.
- **Found.** By the tests of G442, on the tree that lot starts from too (`lead-merge-1224b` merged in `next`, 90 seconds without an end):
  the speed lots brought `empty` beside the measures nested deep of G541, whose own path keeps what it told. Not corrected there.
- **Want.** What `empty` told of a measure kept for the query, and `tick` called on the way. The test above guards it.
- **Effort.** S.
- **Closed (2026-12-24, branch `claude/kept-rows-and-stale-gaps`).** `Engine::empty_measure` keeps what it told of each measure for the walk (G672, commit 08d0468b), so the work grows with the
  measures and no longer with the paths through them; the walk itself does not look at the query's time. `measures_in_one_context_nest_a_thousand_deep` passes on the merged tree.

### G677. Measures that each read the one before twice take longer than any time limit (2026-12-24, closed 2026-12-24)

- **Gap.** On `lead-merge-1224b`, `deep_tests::measures_in_one_context_nest_a_thousand_deep`
  (`crates/engine/tests/model/deep_tests.rs`) runs without end, a processor busy: stopped after 14 minutes on
  `claude/clock-and-zones`, after 45 s (`timeout`) at b1c7f5e1 without this branch.
- **Measured** (`[Mi] = [Mi-1] - [Mi-2] + i` over 12 rows, `SUMMARIZECOLUMNS(T[g], "x", [Mn])` with `--timeout-ms 3000`, a
  debug build on a shared machine): 20 levels 0.08 s, 24 0.18 s, 28 0.6 s, 32 4.3 s, 34 10.9 s, 36 stopped after 15 s. About 1.6 times
  longer a level, and past the time limit asked. `ROW("x", [Mn])` does not grow.
- **Why.** A stack taken while the test ran shows `Engine::empty` (`crates/engine/src/preview_eval_held.rs`) in itself: it
  asks what an expression is without rows, follows each measure it meets every time it meets it, and remembers no
  answer. It does not look at the call's time limit. It came with the speed lots, the depth with G541.
- **Left.** Remember a measure's answer, or stop after a number of steps (`None`: not known), and look at the time limit.
- **Effort.** S (estimated). **Priority.** P1: one query or page can keep a processor until the program is stopped.
- **Closed (2026-12-24, branch `claude/kept-rows-and-stale-gaps`).** The same fault as G662, mended by G672 (`Engine::empty_measure`, commit 08d0468b). Its test passes on the merged tree.

### G679. A query over measures that each read two others never ends (2026-12-24, closed 2026-12-24)

- **Seen.** `deep_tests::measures_in_one_context_nest_a_thousand_deep` (`crates/engine/tests/model/deep_tests.rs`) does not end:
  stopped after more than an hour here, and after two minutes on `lead-merge-1224b` merged into `next` (6f5be841), without the
  changes of the branch that found it (`claude/messages-say-what-to-do`). It holds up the engine's `model` tests.
- **Why.** `Engine::empty` (`crates/engine/src/preview_eval_held.rs`) works out what an expression is where no row is shown, and
  follows a measure into its definition each time it is named, keeping no answer. With `[M2] = [M1] - [M0]`, `[M3] = [M2] - [M1]`…
  each level doubles the work or nearly, and only the depth is bounded. The stack of the running test is
  all in it. The rest of the evaluation computes such a measure once for the same filters (G541).
- **Want.** One answer kept per measure (with the tables it adds to `tabs`), or a bound on the steps past which it is not known.
- **Who meets it.** Reports whose measures build on one another, each reading two or more: a query seems to hang.
- **Effort.** S. **Priority.** P2.
- **Closed (2026-12-24, branch `claude/kept-rows-and-stale-gaps`).** The same fault as G662, mended by G672 (`Engine::empty_measure`, commit 08d0468b). Its test passes on the merged tree.

### G682. Measures that each read two others take exponential time (2026-12-24, closed 2026-12-24)

Found by [G438](../gaps-open.md#g438-a-save-and-a-refresh-hold-the-whole-datamodel-2026-12-23)'s test runs, on `lead-merge-1224b`
without that work too.

- **Gap.** `SUMMARIZECOLUMNS(T[g], "x", [Mn])` over measures `[Mi] = [Mi-1] - [Mi-2] + i` takes 0.17 s at 26 levels,
  1.1 s at 30 and 8 s at 34. `deep_tests::measures_in_one_context_nest_a_thousand_deep` (`bicraft-engine`, `model`) runs until it is
  stopped, so the gate does not end either. Two lots met: the measures nested 4,096 deep
  ([G541](#g541-measures-nested-more-than-24-deep-are-not-evaluated-2026-12-24-closed-2026-12-24)), and `Engine::empty`
  (`crates/engine/src/preview_eval_held.rs`), which asks what a measure is where no row shows and goes down
  each measure as many times as it is read. Its cap on depth (`MAX_EXPR_DEPTH`, 160) does not bound that.
- **Want.** What `empty` found of a measure kept for the rest of the walk (or a cap on the expressions it visits), and the
  same looked for in the other walks over measures' bodies.
- **Where.** `crates/engine/src/preview_eval_held.rs`.
- **Effort.** S.
- **Closed (2026-12-24, branch `claude/kept-rows-and-stale-gaps`).** The same fault as G662, mended by G672 (`Engine::empty_measure`, commit 08d0468b), in the rows a cell keeps too
  (`reads_rows_of`). Its test passes on the merged tree. The like walk left, `over_row_at`, is in
  [G672](../gaps-open.md#g672-the-merges-of-24-december-after-eight-read-again-what-is-left-2026-12-24).

### G685. Measures nested a thousand deep do not finish (2026-12-24, closed 2026-12-24)

- **What.** `deep_tests::measures_in_one_context_nest_a_thousand_deep` (`crates/engine/tests/model/deep_tests.rs`, G541)
  was stopped after 20 minutes on one thread, and after 90 seconds when run alone on `lead-merge-1224b` without the
  work of G684. The other tests of nested measures pass.
- **Not looked into.** Which of its six kinds of measures does not end, and which merge brought it: G541 evaluated each
  measure once for the same filters, which something merged since may no longer do.
- **Effort.** S to M.
- **Closed (2026-12-24, branch `claude/kept-rows-and-stale-gaps`).** The same fault as G662, mended by G672 (`Engine::empty_measure`, commit 08d0468b): the kind of measures that did not end was
  the one where each reads the two before it. Its test passes on the merged tree.

### G625. Two tests fail on `lead-merge-1224b` (2026-12-24, closed 2026-12-24)

- **What.** Two tests fail on `lead-merge-1224b` (086fc940) without any other work, run alone on Linux:
  - `m::tests_large::type_steps_over_a_parquet_file_give_the_evaluators_values` (`crates/data/src/m/tests_large.rs`):
    its last case expects an error for a whole number no Currency holds, and the evaluator gives none;
  - `undo::tests::undo_gives_back_what_was_there_and_redo_the_changed_one` (`crates/engine/tests/commands/undo_tests.rs`),
    1 sequence of 56 (case 16, seed 1, `report.new {}` saved at the end): the snapshot of a session with a report
    has `/model/data_state`, that of a new one over the saved file has none.
- **Left.** Which of the lots merged that day each comes from was not looked for. The first is the reader's (G262)
  or the evaluator's Currency; the second, what the kept data says (G270) against what undo compares (G478).
- **Effort.** S each.
- **Closed (2026-12-24, branch `claude/kept-rows-and-stale-gaps`).** The Parquet test was wrong: a whole number no Currency holds is an error of its cell, not of the query, on
  either path (G578). The undo test left out what a `model.bim` cannot keep (`data_state`, G620, commit f919c6fc). Both pass on
  the merged tree.

### G626. Checks that fail on the merged tree (2026-12-24, closed 2026-12-24)

- **What.** On `lead-merge-1224b` at c3afe887, before any change of the lot that found them, on Linux, each time it is run:
  - `m::tests_large::type_steps_over_a_parquet_file_give_the_evaluators_values` (`bicraft-data`): the evaluator gives no
    error for a whole number too large for a currency (`assert!(slow.is_err())`, the last line).
  - `undo::tests::undo_gives_back_what_was_there_and_redo_the_changed_one` (`bicraft-engine`, `--test commands`): 1 of 56
    sequences, case 16: after `report.new {}` the snapshot has a `/model/data_state` that a new session over the saved
    file has not.
  - `cargo xtask temp-dirs`: `crates/engine/examples/deep_bench.rs` line 185 calls `temp_dir` directly.
- **To do.** Say for the first whether the evaluator or the test is wrong, and correct each.
- **Found by.** G583; not corrected there.
- **Effort.** S for each.
- **Closed (2026-12-24, branch `claude/kept-rows-and-stale-gaps`).** The two tests as in G625; `crates/engine/examples/deep_bench.rs` takes its folder from the guard that removes it, and
  `cargo xtask temp-dirs` passes.

### G638. A project with an older Desktop cache becomes a PBIX of old rows (2026-12-24, closed 2026-12-24)

- **What.** A project refreshed by BIcraft keeps its rows in `.pbi/bicraft-data.bin`, and reads them when they are newer
  than Desktop's `.pbi/cache.abf`. `file.save_as` and `file.convert` to `.pbix` take the cache whenever there is one, whatever
  its age: the PBIX has the older rows, and nothing says so.
- **Seen (2026-12-24, on `claude/merge-conversions`).** A table of one CSV value `1`, saved as a PBIX, then as a project with its
  cache; the file changed to `2`, the project opened and refreshed. The open project answers `2`, the PBIX saved from it
  `1`. Without a `cache.abf` the kept rows are written (G618).
- **Left.** `source_data` (`crates/engine/src/convert.rs`) to follow `refresh::active_snapshot`, as the preview does: the tables the
  snapshot holds with its rows, the others from the cache, or a refusal that says to refresh. Older than the two
  branches merged there: read in the code of both, seen on the merged tree only.
- **Effort.** S. **Priority.** P2.
- **Closed (2026-12-24, branch `claude/kept-rows-and-stale-gaps`).** `file.save_as` and `file.convert` write, for each table, the newest rows its present query gave: the last refresh's when they
  are newer than the cache, else the cache's (`crates/engine/src/kept_rows.rs`,
  [data-sources.md](../formats/data-sources.md#the-rows-a-project-keeps-g270), *In a PBIX*). The answer's `read_at` and a warning say when
  they were read, and so does each partition's `RefreshedTime`. Calculated tables and columns follow; one that cannot be computed is
  named. Random orders of refreshes, edits, saves and Desktop's own writes agree with a model of what the rows should be
  (`a_pbix_has_the_newest_rows_known_in_any_order_of_events`). What was found on the way is [G706](#g706-the-rows-a-project-keeps-outside-a-save-as-pbix-2026-12-24-closed-2026-12-28).

### G644. A project saved as a PBIX does not use the rows it keeps (2026-12-24, closed 2026-12-24)

Found while opening the files of earlier versions (G538).

- **Done (2026-12-24).** A project saved as another project (`file.save_as`, `project.new`, `file.convert`) takes along the
  rows its last refresh kept: they stayed behind without a word, in every version, and the new project showed no data
  until it was refreshed ([data-sources.md](../formats/data-sources.md#the-rows-a-project-keeps-g270)).
- **Left, in BIcraft.** The same project saved as a PBIX runs its queries again: a table over a file outside `data_root`, a
  database or the web is refused by name, though its rows are kept and shown (`from_scratch_error`,
  `crates/engine/src/convert.rs`). Nothing is lost and the message says what to do; `empty_tables` writes the table without rows.
- **How.** Give the structural save the fresh tables of `open_snapshot` (`crates/engine/src/refresh.rs`) before it loads a
  query (`load_table`, `crates/engine/src/pbix_struct.rs`), and say in the result how old they are.
- **Effort.** S. **Priority.** P2.
- **Closed (2026-12-24, branch `claude/kept-rows-and-stale-gaps`).** The rows kept are written without asking a source, with a cache or without (G618 had done the second), for tables of
  several partitions and of an applied refresh policy too, and after a table or a column was renamed or a calculated column changed:
  the note `rows_of` of the file says which query gave the rows (`crates/engine/src/kept_rows.rs`; tests as in
  [G638](#g638-a-project-with-an-older-desktop-cache-becomes-a-pbix-of-old-rows-2026-12-24-closed-2026-12-24)). What is left is [G706](#g706-the-rows-a-project-keeps-outside-a-save-as-pbix-2026-12-24-closed-2026-12-28).

### G637. An editor's bookmark that names a hidden column no longer says so (2026-12-24, closed 2026-12-24)

- **Evidence.** On `lead-merge-1224b`, `model_roles_hide_hidden_names_in_bookmarks_queries_and_calculated_tables`
  (`crates/mcp/tests/http_viewer.rs`) fails on Linux each time, alone or with the others: the answer to an
  editor who applies the bookmark `Mailing` has empty `bookmark_filters` and no warning, where the test expects
  the column `Email`. The reader's half of the test, which hides the name, passes.
- **Cause.** Not looked for.
- **Effort.** S.
- **Closed (2026-12-24, branch `claude/kept-rows-and-stale-gaps`).** A bookmark captured holds the page shown (G594): the test captured one while another page was, so it had no filter to name. It shows the page first since commit 3dd7c469 and passes on the merged tree, the editor's half as the reader's; the code had no fault.
### G491. A filter table over columns of several tables is refused in a query (2026-12-23, closed 2026-12-24)

- **What.** A query whose filter table holds columns of two tables is refused by `dax.evaluate`: "a filter table
  whose columns come from several tables" (`crates/engine/src/preview_eval.rs`). A visual filtered by a
  measure over two grouping columns sends one:

  ```text
  DEFINE VAR __F0 = FILTER(KEEPFILTERS(SUMMARIZECOLUMNS('Product'[Range], 'Date'[Year], "v", [Sales])), [v] > 100)
  EVALUATE SUMMARIZECOLUMNS('Product'[Range], 'Date'[Year], __F0, "a", [Sales])
  ```

  The same filter over the columns of one table is answered. BIcraft's own visuals do not go through such a
  query and keep their measure filters; what is refused is a query copied from a report, or written by hand.
- **Want.** The rows of the facts whose combination of the two columns is in the filter table
  ([SUMMARIZECOLUMNS](https://learn.microsoft.com/dax/summarizecolumns-function-dax),
  [CALCULATE](https://learn.microsoft.com/dax/calculate-function-dax)): the filter on a fact is a set of pairs, not
  one set for each column.
- **Found by.** The unseen-data bench ([G490](../gaps-open.md#g490-the-engine-on-data-it-was-not-tuned-for-2026-12-23)), which
  filters by the first column alone since (`Kind::Above`, `xtask/src/engine_unseen/asks.rs`); give it both back when
  this is done.
- **Effort.** M. **Priority.** P2.
- **Done (2026-12-24, branch `claude/measure-for-each-row`).** Each table keeps the rows with a value of its own columns the filter
  holds, then each table that leads to several of them keeps the combinations themselves; a grouping by these columns lists those
  kept alone, and `ALLSELECTED` restores such rows ([storage-engine.md](storage-engine.md#values-kept-together-preview_eval_togetherrs-2026-12-24-g491)).
  Compared with each pair added up alone, over random models. The unseen-data bench filters by both columns again.
  What only Desktop can settle is in [G642](../gaps-open.md#g642-twelve-businesses-against-another-engine-2026-12-24).

### G687. Rows unmatched through an inactive relationship give no blank member (2026-12-24, closed 2026-12-24)

- **Gap.** A wrong answer. When only an inactive relationship has rows without a match (tasks that are not closed, orders not
  shipped), BIcraft gives the one side no blank member. `SUMMARIZECOLUMNS('Calendar'[Month], "Opened", [Total], "Closed",
  CALCULATE([Total], USERELATIONSHIP(Tasks[Closed], 'Calendar'[Day])))` then lacks its "(Blank)" row, which holds the total of the tasks
  not closed: 4,055,165 of `tasks 01`, seed 240621 at 1 M rows (seeds 2 and 811478 the same). Nothing says that rows are missing.
- **Source.** Microsoft Learn, "Active vs inactive relationship guidance", section "Inactive relationships"
  (<https://learn.microsoft.com/en-us/power-bi/guidance/relationships-active-inactive>, page of 2026-12-16): table expansion considers inactive
  relationships too, so a slicer over the date table offers a blank because some ship dates are blank. This answers
  the first question [G572](../gaps-open.md#g572-a-page-against-sql-what-is-not-settled-or-compared-2026-12-24) left for Desktop.
- **Found by.** The same question asked as SQL ([G686](../gaps-open.md#g686-the-slowest-questions-of-unseen-data-what-costs-them-2026-12-24)). `engine-bench
  unseen answers` could not see it: the general evaluator, which it compares with, does the same.
- **Want.** The blank member whenever any relationship to the table has unmatched rows, active or not, in the evaluator, its fast paths, the lists
  of slicers and the pages; the plain total beside it stays blank on that row. A look in Desktop at the visual and at `VALUES` of the column.
- **Effort.** S to M (estimated). **Priority.** P1: a total short of rows, without a word.
- **Closed (2026-12-24, branch `claude/blank-of-an-inactive-link`).** Any relationship with unmatched rows gives its one side
  the blank member, active or not: in the general evaluator, the storage engine and every fast path, which ask the one function
  (`Engine::has_blank_row`, `crates/engine/src/preview_eval.rs`), so in `VALUES`, `ALL`, slicers, pages and roles; over the groups a
  DirectQuery source computes (`preview_dq_others.rs`) and over user-defined aggregation tables
  (`preview_user_aggs.rs`). The rule, its sources and what they settle:
  [dax-functions.md](../formats/dax-functions.md#the-blank-member-of-a-table-g687). The comparisons that shared the fault no longer do:
  `unseen_blank_members_match_the_rows` works the members and the sums out from the rows of the files, and the SQL texts
  (`sql.rs`, `oracles/page-sql/pages.py`) count every relationship, of any table, where they counted the active ones of the
  visual's own facts. The everyday measures and three of the twelve businesses had the same fault in their questions, whose
  members DuckDB now lists with the blank one: the engine gives its answers. What waits for Desktop is
  [G742](../gaps-open.md#g742-the-blank-member-of-an-inactive-relationship-what-waits-for-desktop-2026-12-24).

### G731. Wrong or endless answers of the random comparison, older than G730 (2026-12-24, closed 2026-12-24)

Found by G730's longer runs of `every_fast_path_answers_as_the_general_evaluator` and of the page's comparison. Each was
seen on `lead-merge-1224b` without G730's work, with the same values.

- **What.**
  - A blank group is lost by a query that follows others (`Way::Warm`), on a model with calculation groups: `BICRAFT_FUZZ_SEED=200023
    BICRAFT_FUZZ_CASES=12`, test `the_measures_of_a_page_answer_as_the_general_evaluator`, page 0. The rows are right after `dax.clear_cache`.
  - `SUMMARIZECOLUMNS(Cal[Date], "v2", [Worth])`, a `SUMX` with `RELATED`, gives other sums when it follows other queries, on a
    model whose roles filter `Sales`: seed 40000035, query 10.
  - Three models are not answered in the time tried (12 to 14 s each; one of them kept a run of 200 models from ending in
    two hours): seeds 1049, 1168 and 1169. One thread is busy; whether it is the reference or a fast path is not known.
- **Want.** What each kept result does not say in its key; a time limit, or a smaller draw, for the models that do not end.
- **Where.** `crates/engine/src/preview_eval_same_tests.rs`, `preview_eval_page_tests.rs`.
- **Effort.** S to M. **Priority.** P1: a wrong answer, though of rare shapes.
- **Closed (2026-12-24, branch `claude/wrong-answers-of-the-fuzz`).**
  - Other sums (seed 40000035): the fault of [G720](../gaps-open.md#g720-a-filter-and-a-sum-what-is-left-2026-12-24). The prices that
    `[Worth]` reads through `Sales[Prod]` were filed as the products. Seen on the branch that reported it, and gone there with the correction.
  - The blank group lost (seed 200023): whether a table has a blank member depended on which table was asked first. A product without a row in
    `Info` gives one to `Info`, to its one-to-one partner `Prod` and by it to `Cat`; asked before `Prod`, `Cat` had none. The second time a
    query was asked its filter on `Prod` was kept, and `Prod` not looked at. G687 had already replaced that walk
    (`Engine::has_blank_row`); a test holds it.
  - The three models end. Each has a query that opens a filter context for nearly everything it reads. A DAX query is stopped by its time, which
    these comparisons lift, or past 200 billion rows visited; the reference now stops at 200 million (`REFERENCE_WORK`), and the query is
    counted as refused. A query of 1049 and one of 1168 take some 10 s on each path, and all agree.
  - The random queries are now asked one after another too, nothing forgotten, forwards then backwards, the roles changing between them
    (`queries_that_follow_others_answer_as_each_alone`, `preview_eval_sequence_tests.rs`).

### G263. What the first answer from a large file still waits for (2026-12-23, closed 2026-12-24)

Found while making `file.open` keep the data compressed ([storage-engine.md](storage-engine.md#only-the-blocks-a-query-reads-2026-12-23)).

- **Gap.** The whole `DataModel` part was read from the package, its CRC-32 taken, then copied to be
  kept by the store, though a query needs a quarter of its blocks.
- **Done** (2026-12-23, [benchmarks-log.md](benchmarks-log.md#the-first-answer-with-the-part-left-in-the-file-2026-12-23)):
  the part stays in the file and a query reads the blocks it needs. A thread takes the part's CRC-32
  meanwhile; no value is given before it is found right, and a file changed since it was opened is an error.
  On 4 threads, 10 M rows: a filtered sum 152 → 135 ms, three other queries 5 to 8 % faster; peak
  memory 309 → 117 MB and 367 → 188 MB.
- **Tried, left out.** The columns of a query loaded together, on the pool: 143 → 154 ms for the
  filtered sum, 288 → 308 ms with four columns of the fact (9 runs each, medians). A column's
  blocks, segments and distinct ids already take the 4 threads. Not tried on more.
- **Left.**
  - The backup's directory and metadata, about 15 ms, mostly one thread.
  - A column's bytes are copied out of its blocks, then into its packed words: the first copy is on one
    thread, about 5 ms of the 135 (estimated from a profile), under what is worth its code.
  - Not run on Windows, where the checking thread holds the file open for some tens of
    milliseconds after `file.open`.
- **Where.** `preview_store_part.rs`, `column_packed` in `preview_store.rs` (`crates/engine/src`);
  `RangedDataModel` in `crates/xpress9/src/dec_ranges.rs`.
- **Effort.** S.
- **Closed (2026-12-24, branch `claude/first-answer-from-a-file`).** The copy is gone, the metadata at the end of the backup is
  decompressed with its directory, and the file is checked while the columns are scanned. What is left, the run on
  Windows among it, is [G776](../gaps-open.md#g776-the-first-answer-from-a-file-what-is-left-2026-12-24).

### G493. The last bit of a sum of doubles depends on the way it is added (2026-12-24, closed 2026-12-24)

- **Closed (2026-12-24, branch `claude/cards-and-doubles`).** One rule everywhere, the exact sum rounded once
  ([storage-engine.md](storage-engine.md#sums-of-doubles-cratesscansrcexactrs-realsrs-2026-12-24-g772)). A zero's sign is gone too. What is
  left of sums of doubles is [G772](../gaps-open.md#g772-sums-of-doubles-what-is-left-2026-12-24).

- **Gap.** The evaluator adds doubles by the values a group holds, each times its rows, when the groups times the
  column's distinct values make at most 4 Mi slots, else in the order of the rows; the general evaluator adds them in the
  order of the rows. The last bit can differ, so two sums that are equal in decimals can come in another order: with seed
  777123 of `engine-bench unseen answers`, two devices at 97.85 swap places in a table sorted by the sum, before and
  after branch `claude/fast-path-edges`. A threshold that also followed the rows, tried and dropped there,
  changed the places `RANKX` gave to products, whose sums it reads from two groupings: the 4 Mi rule could do the same
  where one grouping of a visual is under it and the other over (not seen).
- **Also a Currency (2026-12-24).** `SUMX(T, IF(T[q] > 5, T[amount], 0))`, `amount` a Currency, adds doubles since the speed
  lots, as the general evaluator does: 15061709.45999992 where 15061709.46 came before (bench star, December 2024, 1 M rows).
  `SUMX(FILTER(…), T[amount])` stays exact. Only Desktop can say which type and digits Microsoft's engine gives here.
- **A zero's sign (2026-12-24, found by the test of `claude/percentiles-and-doubles`, there before it).** A decimal column whose
  values are all whole is added as whole numbers, so the sum of rows that all hold −0 is 0 where the general evaluator gives −0:
  seen only through `1 / SUM(…)`, `Infinity` against `-Infinity`.
- **Want.** One sum whatever the way: an exact accumulation rounded once (each value's bits added in fixed point), in the
  kernels, the iterators by blocks, the kept aggregations and the general evaluator; its cost measured first.
- **Where.** `hist_card`, `FloatSums`, `scan::float_sums`, `preview_eval_blocks.rs`.
- **Effort.** M. **Priority.** P3.

### G694. A table of a very large dimension's columns ends in an internal error (2026-12-24, closed 2026-12-25)

- **Gap.** `members 25` of seed 738451 of `engine-bench unseen`: town, name and birth date of the 1 M and
  10 M members (four times as many as the rows of the facts) with a sum, first 502 rows, answers "internal error in the preview evaluator" after
  0.8 s. The same before and after branch `claude/many-to-many-scans`, which only met it; 26 other queries of the model answer.
- **Why it matters.** An ordinary table over a customer list; the message says nothing to its reader.
- **Where.** Not looked for: one of the places that give `internal()` when a grouping's combinations are numbered or listed
  (`preview_eval_numbered.rs`, `preview_eval_held.rs`, `combos_scan`).
- **To see it.** `cargo xtask engine-bench unseen run --seed 738451 --only members --rows 1000000 --bin EXE --work DIR`.
- **Effort.** S (estimated). **Priority.** P1.
- **Depends on.** Nothing.
- **Closed (2026-12-25, branch `claude/asked-again-and-large-dimensions`).** `Places::of` (`preview_eval_held.rs`), which finds each combination of a table's
  columns in their list, numbered them at once: two numbers of 32 bits must hold the columns, and 6,000 towns by a million names, or a
  million names by 25,000 dates, do not fit in one. They are numbered in steps now (`Numbered::of_list`), as the combinations of a scan
  already were, so no number of columns or values ends there. Test: `a_table_by_columns_of_a_very_large_dimension_is_answered` (three
  columns of 70,000 values), seen failing with the message of this gap.
  - **Elsewhere.** Each of the places that give `internal()` was read (97, `preview_eval*.rs`). This was the only one that a size alone reaches: the
    others follow a scan whose worker failed, or a check made before (`Key::new`, `Combined::fits`, `hist_card`, the span of `all_group_codes`).

### G766. A scan to fold is looked for among all those kept (2026-12-24, closed 2026-12-25)

- **What.** A context whose aggregation is not kept asks `fold_from_finer` (and `refold`) for a kept scan to make it from. Both look at every
  kept entry, one after the other, and compare its key. Iterators in one another that are evaluated one by one make an entry for each
  context, so the time grows with the square of the contexts.
- **Seen on** the random comparison of folded members (`preview_eval_percell_tests.rs`): an iterator in an iterator in the rows of
  `ADDCOLUMNS`, over a few hundred rows, 9 to 17 s for a query in a test build with few groups allowed
  (`Way::Fused`); with the cells evaluated one by one (`Way::NoCells`), twenty models took over an hour. Each stack
  sampled was there. There before the folds of members, on tables of all sizes; the five seconds of a query stop it in the
  product. Not measured in a release build.
- **Left.** Keep the entries by aggregation and column (the filters and relationships after), so that the search reads those that may do; a bound
  on how many are looked at would do less.
- **Effort.** S (estimated). **Priority.** P3.
- **Closed (2026-12-25, branch `claude/asked-again-and-large-dimensions`).** The scans that have groups are filed by aggregation, column, relationships and
  terms, then by their filters (`preview_eval_entries.rs`): a context looks at those of its own filters or of some of them. The test
  `a_scan_to_fold_is_looked_for_among_those_of_its_filters` counts them, fewer than 100 among 10,000 kept. Seen failing without the filing
  (10,012 looked at). An iterator in an iterator in the rows of `ADDCOLUMNS`, few groups allowed, a test build, processor time: 240 rows
  3.6 s → 1.6 s, 480 rows 18 s → 7.6 s, 960 rows stopped at 45 s → 24 s. What is left still grows faster than the rows: each context
  is a scan of its own. Not measured in a release build, where the five seconds of a query stop such a question.

### G767. A many-to-many grouping asked again loses its blank member (2026-12-24, closed 2026-12-25)

- **What.** `SUMMARIZECOLUMNS(Team[Size], "v0", CALCULATE([Lines], Team[Size] <> BLANK(), FILTER(Sales, Sales[Qty] > 0)))`, `Team` related many to
  many to `Sales` both ways, in a model with calculation groups: the first answer has the groups of a blank `Size` and of 1, six rows
  each, as the general evaluator does; the same query asked again (`Way::Warm`) has the group of 1 alone.
- **Found by** the random comparison `every_fast_path_answers_as_the_general_evaluator`: `BICRAFT_FUZZ_CASES=12 BICRAFT_FUZZ_SEED=730084`, with
  the draws of branch `claude/join-the-averages`. `lead-merge-1224b` (`ccc688ed`) with that test file gives the same wrong answer, so it is
  older than the members folded by cell. Not corrected there. Whether the calculation groups matter was not looked at.
- **Left.** What the first asking keeps that the second reads otherwise; a test of its own.
- **Effort.** S to M (estimated). **Priority.** P1: a wrong answer.
- **Closed (2026-12-25, branch `claude/asked-again-and-large-dimensions`).** Not a matter of asking again: the answer was wrong each time, from cold caches
  too, with or without calculation groups, for a relationship filtered one way or both. The comparison tries the warm caches first, and named the first way that differed.
  - **Cause.** The filter over the rows of `Sales` was replaced by the filters its rows were seen under (`Engine::unfold`), read as one context with those
    around it. The blank `Size` of the cell and `Size <> BLANK()` were then asked of one team, where two teams of one tag meet
    them. So was `CALCULATE([Lines], Team[Size] > 0, Sales)` inside a filter on another size. Now the two are one context only when every row leads to one row of
    the tables they are on, or when one set of filters holds the other (`Engine::one_conjunction`).
  - **0.14.0 has it**: the same `unfold` but for a field added since (`f5a4a28dc`), and `RANKX` as here. The two tests below run on that code: see the progress log.
  - **What the kept results say**, each key against what makes the value, is a table of
    [storage-engine.md](storage-engine.md#what-each-kept-result-depends-on-2026-12-25-g767). One omission gave wrong answers: a measure that asks for its grouping
    (`ISINSCOPE`), ranked among by `RANKX` or read by the condition of a `FILTER` over the facts, had the values kept under another grouping. Another
    did, that of this gap's title: under several roles that hide a table's blank row, the list of the combinations of its columns kept for a table
    without a value was read for one with a value, which lost the facts under blank, and the other way round one showed the hidden row (from 4,096
    combinations or 65,536 rows). Both are in the keys. The
    filters `ALLSELECTED` restores, the calculation groups applied and the subtotal being made are said too; no wrong answer
    was seen without them.
  - Tests: `two_filters_through_a_many_to_many_relationship_are_met_apart`, `a_measure_that_asks_its_grouping_is_kept_for_that_grouping`,
    `a_list_with_a_hidden_blank_row_is_not_kept_for_one_without`, each seen failing without its part.

### G831. Several users at once: a question beside another builds the relationships' maps again (2026-12-25, closed 2026-12-26)

- **Done (2026-12-25, branch `claude/bench-large-and-shared`).** `cargo xtask open-bench shared` asks BIcraft's server and the other engines with 1, 4 and 16 askers for a fixed time, every answer compared during the run. No
  engine code changed. Rules in `oracles/open-bench/METHOD.md`, figures in `oracles/open-bench/RESULTS.md`, both private. No wrong answer and no refusal in its 18 runs (three models at 10 M rows, its cache off, then on).
- **What it showed.** On `events`, whose dimension has about a million members, four askers together get 20 answers a second where one gets 37, and with BIcraft's own cache on 86 where one gets 185. An evaluation that
  finds the session's state busy works on a copy (`preview_fork.rs`), and that copy does not have the relationships' code maps (`State::rel_indexes`): it builds them again, for itself, and drops them. Timed alone
  and by four at once, the questions that go through the relationship take some 200 ms more outside the store; those that read the facts alone take nothing more. The two other models, whose dimensions
  are small, gain with four askers (76.8 → 95.0 and 51.7 → 65.2 answers a second).
- **Left.** (1) Give the maps to the copies, as the registry and the measures' facts are, and take back those a copy built first. S to M. (2) On a model of 100,000 rows, 16 askers keep BIcraft on 2.1 of 4 processors: short
  questions wait for the main state up to 10 ms before they work beside it (`FORK_AFTER`, `HELD_LONG`); seen, not traced. S. (3) `dax.clear_cache` waits until nobody asks, so that nobody can measure a server without its caches but by
  the way of the bench: a query that defines a table of its own keeps nothing. That way also asks questions of an import in no file, which `dax.clear_cache` lets go of
  ([G829](#g829-what-the-bench-that-counts-loading-showed-of-loading-2026-12-25-closed-2026-12-26)): the whole bench could count loading without a file with it, and does not yet. S. (4) One seed, three models, at 10 M rows; no real set.
- **Where.** `crates/engine/src/preview_fork.rs` (`Seed`, `fork`, `harvest`), `preview_eval_rels.rs` (`RelIndexes`); the harness in `xtask/src/open_bench/shared.rs`, `oracles/open-bench/shared.py`.
- **Effort.** S to M (estimated). **Priority.** P2.
- **Closed on 2026-12-26** (branch `claude/shared-readers`): the first point is done; the others are in [G836](../gaps-open.md#g836-several-evaluations-at-once-what-is-left-2026-12-25).

### G822. A year to date under other days shows a month that the reference leaves blank (2026-12-26, closed 2026-12-26)

- **The published 0.15.0 has it (seen on its code, 117fc8e70), and measures people write show it.** The file named below came after 0.15.0, but the fault is older (G760): a year to date
  under a condition on another column of the calendar, read in another period.
  - The simplest: `TOTALYTD([YTD], 'Date'[Date], 'Date'[Month] <= 6)` where `[YTD]` is a `TOTALYTD` itself. A more usual one: `[First half YTD] = CALCULATE([YTD], 'Date'[Month] <= 6)` read a year before,
    `CALCULATE([First half YTD], SAMEPERIODLASTYEAR('Date'[Date]))`, by month: from July on it shows the year to date of each month of last year, where no day of a first half is left and the cell is blank.
  - It takes three things: a date function or `MAX('Date'[Date])` read inside, a period or a condition on the day around it, and beside that or between them a condition on another column of the calendar (month, year,
    day of the week). `CALCULATE([YTD], 'Date'[Month] <= 6)` alone in a visual, and a period with a condition over a plain sum, were right.
- **What.** In a visual by month, `[Units] - CALCULATE(CALCULATE(TOTALYTD([Units], Cal[Date]), FILTER(ALL(Cal[Date]), Cal[Date] = MAX(Cal[Date])), Cal[Month] > 2),
  PREVIOUSMONTH(Cal[Date]))`, over a calendar of 2021-01-26 (month 1) and 2021-02-06 (month 2) and one sale of 4 on the first day, gives a row of -4 for February. The general evaluator, and
  the engine asked for that cell alone, leave it blank.
- **How it is met.** `conditions_up_to_a_value_of_the_cell_answer_as_the_general_evaluator` with `BICRAFT_FUZZ_SEED=8202060 BICRAFT_FUZZ_CASES=12` (first with seed 8202003 and 2,400 cases). The tree
  this branch started from gives it too, and seed 8101001 passes with 2,400 cases: it takes a condition on the month beside one on the day, both within the days of another month.
- **Cause, as first written.** Not looked for. The cells of such a total are made together in `preview_eval_upto.rs` (G804): the condition on the month is the first place to look at. What Desktop answers was not observed.
- **Where.** `crates/engine/src/preview_eval_upto.rs`, `preview_eval_periods.rs`; the comparison in `crates/engine/src/preview_eval_same_tests.rs`.
- **Effort.** S to M (estimated). **Priority.** P2.
- **Closed (2026-12-26, branch `claude/periods-wrong-cell`).**
  - **Cause.** Once a period, or a condition on the day, has set the days of the cells, these are kept as runs apart from the filter context. A condition on the month set beside them, or within them, stays in the
    context: the scan obeyed it, but the next date function, the bounds of `DATESINPERIOD` and `DATESBETWEEN`, the first or last day with rows and `MAX('Date'[Date])` read the runs as if it were not there.
  - **Now** they read the days that every filter leaves (`Engine::shown_days`, `preview_eval_periods.rs`): the runs, less what the other filters that reach the calendar hide, asked of the evaluator's own
    context once for all the cells. The cells stay made together, since those filters are the same for all of them. Where a grouping column of another table reaches the calendar (its days then differ from cell to cell), each cell is worked out alone.
  - **Its brothers.** The random comparison draws two to four conditions, periods, balances, running totals, windows and ranks one within the other, over calendars marked as the date table, related by their dates alone, or related by a
    whole number, with days missing, dates twice, months without a sale, starting and ending within a month. Forty seeds of 2,400 questions of two values
    each, drawn after the correction (82200000 to 82590000): one question differs, by another cause, corrected as
    [G858](#g858-the-first-or-last-day-with-rows-is-looked-for-on-the-calendar-rows-of-other-cells-2026-12-26-closed-2026-12-26).
    Each of three parts of 240 cases tried on the code without the correction shows a wrong cell; their seeds are kept in the test.
  - **Speed.** On 300,000 rows and two years of days, ten measures by month, by day and by day and kind, the two ways by turns in one program: 0.73 to 1.03 times the time before, the least where fewer
    days are left to add. Every one of them is still made in one pass.
  - Tests: `a_year_to_date_reads_the_days_a_condition_beside_leaves`, `conditions_up_to_a_value_of_the_cell_answer_as_the_general_evaluator` (seed 8202060 kept) and
    `periods_within_conditions_on_other_columns_answer_as_the_general_evaluator`, each seen failing without the correction, the first and the last on 0.15.0's code too. `periods_over_other_calendars_answer_as_the_general_evaluator` compares the
    older questions over the same calendars; it found nothing.
  - **Not settled here**: what Power BI Desktop answers was not observed; the general evaluator, and the cell asked alone, are what the answers are compared with.

### G858. The first or last day with rows is looked for on the calendar rows of other cells (2026-12-26, closed 2026-12-26)

- **The published 0.15.0 has it** (seen on its code, 117fc8e70, by the seed below): `CALCULATE([Lines], LASTNONBLANK('Date'[Date], CALCULATE(COUNTROWS(Sales))), ALL('Date'))` by day of the week, over a
  calendar related to the facts by a whole number and not marked as the date table, where one date is on two rows of two weeks or months. A cell whose own rows have no sale showed the sales of the other row of its date.
- **Cause.** The cells know their days, not their rows, and the rows of the facts are read by day: two rows of one date were read as one. It is right as soon as a date is on one row, as in every calendar that is
  marked or related by its dates.
- **Closed (branch `claude/periods-wrong-cell`).** With a date on two rows, and a column of the calendar beside the day in the grouping, each cell is worked out alone (`Engine::days_tell_rows`, `preview_eval_periods.rs`); a date column that relates the calendar is known to
  hold each date once, and is not gone through. The other
  functions of dates read the days alone, which two rows of one date do not change.
- **Found by** the comparison of G822, `BICRAFT_FUZZ_SEED=82480088 BICRAFT_FUZZ_CASES=12`: one of some 70,000 questions. The seed is kept in
  `periods_within_conditions_on_other_columns_answer_as_the_general_evaluator`; `periods_over_dates_on_two_rows_answer_as_the_general_evaluator` draws such calendars and such questions alone. Both were seen failing without the correction.

### G829. What the bench that counts loading showed of loading (2026-12-25, closed 2026-12-26)

- **What.** Seen while the harness was written, not corrected: this work changed no engine code.
  - **`dax.clear_cache` lets go of the rows of a table imported in the session and not saved yet**: the next question reads the source again, 2 s for 10 M rows where it takes 15 ms once the file is saved.
    The command's own description says that it keeps the opened data. The bench empties the caches before every question, so it has to save the model first, and what saving takes counts as
    BIcraft's loading; the other engines keep the data in memory without a file.
  - **A `Table.RenameColumns` over `Parquet.Document` makes the load 2 to 5 times longer**: 0.15 s against 0.08 for a model of 100,000 rows with three long texts, 1.05 against 0.19 for one of 201
    columns, where a renaming should cost nothing. The bench's files have the model's own names since, so its figures do not show it.
- **Left.** (1) Keep the loaded rows of an unsaved table through `dax.clear_cache`, and drop only what was computed from them. S to M. (2) Push the renaming into the reader of Parquet, as a choice of
  columns is. S to M. Neither was looked into further than the measures above.
- **Where.** `clear_cache` in `crates/engine/src/preview.rs`; `crates/data/src/m/fastparquet.rs` (by its name, not from a profile).
- **Effort.** S to M each (estimated). **Priority.** P2.
- **Closed (2026-12-26, branch `claude/loading-first`).**
  - `dax.clear_cache` keeps the rows of a table never saved. It did so already for a table whose name is in ASCII; what is kept of a table goes by its
    name in lower case, and the name of `Écritures` was not found again, so its file was read for each question. A relationship drawn between imported
    tables dropped the rows too, past 5,000,000: it is now checked on them, and they stay. Tests: `the_rows_of_an_unsaved_table_stay_when_the_caches_are_emptied`,
    `a_relationship_is_checked_on_the_rows_an_import_read`.
  - Any number of steps that choose, order, rename or type columns, in any order, are worked out before a Parquet, CSV, DuckDB or SQLite file is read, and
    leave it read by columns ([parquet.md](../formats/parquet.md#large-files)). Test: `steps_on_whole_columns_leave_a_file_read_by_columns`, and random chains of
    steps compared with the evaluator.
  - What is left of loading is [G834](#g834-loading-into-memory-what-is-left-2026-12-26-closed-2026-12-31).

### G863. A question can wait for ever: a distinct count by many groups, first read by several threads at once (2026-12-26, closed 2026-12-26)

- **What.** `same_tests::user_defined_aggregations_answer_as_the_detail_table` stopped for ever once, on Linux with 4 threads (`BICRAFT_FUZZ_SEED=586453855`, 45 minutes with no processor at work, then ended by hand). The stacks, read with `gdb`: four threads read the
  same `Distinct::count` from the loop of `spread_over` (`preview_eval_fan.rs`, `holds_row`). `Counted::all` (`crates/scan/src/distinct.rs`) counts every group under a `OnceLock`, by a loop of the pool. The thread that entered first waits for
  the tasks of its loop, the three workers that would run them wait for the `OnceLock`. A user would see a question that never ends; whether its time limit stops it was not looked at.
- **Since when.** Not from the branch that found it (`claude/join-loading-first`): `distinct.rs` and `preview_eval_fan.rs` are those of `lead-merge-1225c`, the code is of 2026-12-24 and 25 (G758, G810). It is a race: the five other seeds passed, and this one was seen once.
- **Left.** No loop of the pool under a lock that its tasks may wait for. `pool::is_inside`, made for the same fault in `rows_per_thread` (G829), tells a task of a loop: such a caller could count on its own thread, or without keeping the counts. A test of several tasks that
  read one `Distinct` first at the same time, as `pool_rows_per_thread_asked_first_inside_a_loop_do_not_wait` does. Then the other `get_or_init` of `crates/scan` and `preview_store.rs` that start a loop, looked at one by one. S to M.
- **Where.** `crates/scan/src/distinct.rs` (`Counted::all`), `pool.rs`; `crates/engine/src/preview_eval_fan.rs`.
- **Effort.** S to M (estimated). **Priority.** P1.
- **Closed (branch `claude/joined-tree-and-waiting-loops`).** Two rules, in [storage-engine.md](storage-engine.md#worker-pool):
  - `Counted::all`: the first who comes past a few groups makes the counts with every worker, under no lock; whoever comes meanwhile counts its own group.
  - Elsewhere `pool::Once::once` in the place of `OnceLock::get_or_init`: inside a loop, or on a thread of the background, the loops of what makes the value stay on its own thread (`pool::alone`), so it waits for nobody. A thread outside
    every loop has a team of its own, which waits for nothing else, and keeps all of it. The `clippy.toml` of `scan` and `engine` refuses `get_or_init`, so the next one is told before it is run. A loop under such a cell
    is made harmless, not refused at run time: there is no fault left to tell. A lock (`Mutex`, `RwLock`) held around a loop is told by nothing: those were read one by one, below.
  - Seen on the way, corrected too: the backup in memory was read under its lock, by loops (a spill waiting for the lock holds up the tasks that read a segment), and the codes of the few rows known were read under a `Mutex`.
- **The places.** All those of `scan`, `vertipaq` and `engine` were read. "Loop": what makes the value may start one.

  | Place | Loop | Who may ask | Before | Now |
  |---|---|---|---|---|
  | `Counted::all` (`scan/distinct.rs`) | yes | tasks (`holds_row`, `preview_eval_fan.rs`) | waits for ever | no lock |
  | `CodeMap` (`preview_eval_codemap.rs`) | yes | tasks, through `Deref` | could wait for ever; the loops of today ask for its length or make it first | `once` |
  | `Packed::number` (`scan/packed.rs`) | yes | who starts a scan, before its workers | safe unless a task starts a scan of a column of ids far apart | `once` |
  | `rows_measured` (`scan/lib.rs`) | yes | any loop, nested ones too | safe since G829 | the same, `once` |
  | Column places, first and last code, `farthest`, index, numbers, Currency, whole numbers, numbers by row (`DerivedSet`: `preview.rs`, `preview_eval*.rs`) | yes | the question's own thread, and the thread that prepares aggregations | safe between questions; the preparation's threads share their workers | `once` |
  | Counts, numbers as sums add them, flat numbers, row masks, link rows, keys (`preview_eval_storage.rs`, `_blocks`, `_factrows`, `_pred`, `preview_eval.rs`) | no: made before, then put in the cell | the question's thread | safe | `once` |
  | `LateColumn::data` (`preview_store.rs`) | yes, when a table's encoded column is decoded | the question's thread | safe | `once` |
  | Unpacked codes, kinds, blanks, first rows, values one by one and their size, `ComboSet::found`, rows of a table (`Tuples`), `one_each`, order and `value_ids` of the ids, halves of a `ValueTable` | no | tasks | safe | `once` |
  | A segment read when asked (`scan/lazy.rs`), the check of a part left in its file (`preview_store_part.rs`) | no: threads of their own at most | tasks | safe | `once` |
  | Keys of texts compared (`preview_eval_topn.rs`) | no | tasks | safe | `once` |
  | `m.get_or_init(\|\| make(at))` (`_topn`), `KeyColumn` (`_arranged`), keys of `TextKeys` (`_ranks`) | yes for the first | one thread: a `OnceCell` is not shared | safe | as before |
  | Settings, schemas, built visuals, cards, catalogue of commands | no | any | safe | `once` |
  | The pools themselves (`scan/pool.rs`) | no | any | safe | `once` |
  | The bytes of the backup, `RwLock` (`read_unsettled`) | yes | tasks that read a segment, a spill | could wait for ever, with a spill and the preparation of aggregations at once | read outside the lock |
  | `KnownRows::codes`, `Mutex` (`preview_eval_storage.rs`) | yes | the question's thread | safe; another question waited for the loop | read outside the lock |
  | A dictionary being read, `Mutex` (`Stored::read`) | no | tasks | safe | as before |
  | Parts, slots, spare lists, sinks, `Found`, `Lent`, answers and plans kept, `SegCache` | no | tasks, or questions | safe: held for a few steps | as before |
  | The state of a session, of a role | yes, a whole question | other questions, never a task | safe | as before |
  | `Loading`, answers awaited (`Condvar`) | yes | other questions, outside loops | safe | as before |
  | `vertipaq`: cells written out (`coded.rs`, `distinct.rs`), positions of members, parts of its loops | no | any | safe | as before: it starts no loop of the pool but those it is given |

  "Could" is read in the code; only the first was seen. While the 1,974 tests of the two crates ran, a temporary journal noted each loop started under such a cell: 5,500 or so by eleven places, none by a task of a loop but the new
  test; nine were the places of a column on the thread that prepares aggregations, which now ranks it alone.
- **In 0.15.1** (f61d797e6): not `Counted`, nor `CodeMap`. But **`rows_per_thread` and `wake_round_trip_ns` there measure by loops under two `OnceLock`s**, the fault G829 corrected since: a process whose first long loop is one that
  several tasks of another start can wait for ever. `Packed::number`, `KnownRows::codes` and the backup read under its lock are in it too, no way to meet them seen.
- **Speed.** BIcraft alone, before (95e2baea) and after by turns, two builds without link-time optimisation, two models drawn after them (seed 41263, `events` and `survey`, 1 M rows, 30 questions each), sums of medians, ms. 4 threads: 159.7 → 161.9 and
  126.0 → 127.3; 1 thread: 270.8 → 270.2 and 213.0 → 213.6. Five questions of `events` and `survey` came out 11 to 18 % slower on 4 threads, by 0.5 to 1.1 ms; `events` was asked again, five turns of nine runs each: 155.7 → 149.8, and none of them is.
  Not measured: large data, several askers, the preparation of aggregations.
- **Tests**, each seen failing: `counts_first_asked_for_by_the_tasks_of_a_loop_do_not_wait` (the former `distinct.rs`: stopped by its limit of 60 s, every time), `pool_a_value_made_by_a_loop_is_made_inside_another` (`once` without `alone`: the
  same), `a_file_of_the_backup_is_read_outside_its_lock` (the former `read_unsettled`). `pool_alone_keeps_the_loops_on_their_thread` guards the helper.
- **What is left**: a question that waits cannot be stopped, [G879](gaps-done.md#g879-a-question-that-waits-for-another-thread-is-not-stopped-by-its-time-limit-2026-12-26-closed-2026-12-31).

### G878. The tree of 2026-12-26 joined: compiled and tested whole (2026-12-26, closed 2026-12-26)

- **What.** `texts-and-moments-computed-once` and `join-loading-first` were merged one after the other in `lead-merge-1225c` (448b7e2b), with two conflicts settled by hand, and nothing had been compiled since.
- **Found.** Nothing is broken: no line of code was changed for it. The two places were read against both branches. `ColData::moved` hands its codes over, so `of_loaded` packs them or moves them, and `of_made` leaves them one a row, without
  the copy it made before; `doubles` and `are_keys` answer for different forms of values. No count of work changed.
- **Ran** on Linux, 4 cores, 95e2baea: `cargo clippy --workspace --all-targets --all-features -- -D warnings`, clean; the tests of the workspace without the three heavy ones (`xtask/src/heavy.rs`), 9,696 passed, none failed,
  94 ignored; doctests, 7 passed; the wasm32 check of the browser app, the targets of `fuzz/`, `fmt`, `layers`, `docs`, `module-docs`, `temp-dirs`, `messages`, `assets`, `lang --check`, `plan-check`.
- **How.** `cargo test --workspace --no-run`, then each executable with the gate's environment, two at a time, as `cargo test --no-fail-fast` would. Built with `--all-features` first: that turns on `gpu-tests`, whose 85 tests of screenshots want a graphics adapter
  (they pass with a software one, 151 of 151 in `bicraft-desktop`) and under which `a_screenshot_without_a_gpu_renderer_says_so` cannot pass. The gate does not build the tests so; `bicraft-ui`, `bicraft-desktop` and `xtask` were
  built again without it, and are counted as run there.

### G740. A file behind a URL that is not text (2026-12-24, closed 2026-12-26)

- **What.** Get data, Web, reads an answer as JSON, HTML, a delimited text, a gzip file or a ZIP archive. A workbook, a Parquet or a PDF file at an
  address is taken for text: it is listed as one table of unreadable characters, or with an error that does not say what it is
  (found by reading `web_list`; its answer to a workbook is not described further here).
- **Done (2026-12-26, branch `claude/wrong-answers-files`).** They are listed as the file is, over `Web.Contents(url)`, told by their first bytes
  (`an_archive_behind_a_url_is_asked_for_once_and_read_as_a_file_is`).
- **Where.** `web_list` in `crates/data/src/m/navigate.rs`.
- **Effort.** S. **Priority.** P3.
- **Cause.** The cells know their days, not their rows: two rows of one date were read as one. It is right as soon as a date is on one row, as in every calendar that is marked or related by its dates.
- **Closed in 0.15.1 (branch `claude/fix-0-15-1`), as on `claude/periods-wrong-cell`.** With a date on two rows, and a column of the calendar beside the day in the grouping, each cell is worked out alone
  (`Engine::days_tell_rows`, `preview_eval_periods.rs`).
- Test: `periods_over_dates_on_two_rows_answer_as_the_general_evaluator`, seen failing on 0.15.0's code.

### G877. A redacted project has the rows of an older refresh (2026-12-26, closed 2026-12-26)

- **What.** The redacted copy of a project was made from the rows of `.pbi/cache.abf`, also when a later refresh by BIcraft had kept newer
  ones in `.pbi/bicraft-data.bin`: rows deleted since were in the copy; with `data` their texts were replaced, their numbers and dates not.
  Seen from 0.6.0 to 0.15.1 with made-up data (named in [G706](#g706-the-rows-a-project-keeps-outside-a-save-as-pbix-2026-12-24-closed-2026-12-28)).
- **Closed in 0.15.2 (branch `claude/fix-0-15-2`).** The copy's rows are written as a PBIX saved from the project has them (`Kept`, G638), then redacted
  (`crates/engine/src/redact_rows.rs`): the last refresh's when they are newer, the cache's for a table that refresh did not read. A table whose
  query changed since is written without rows, and the answer names it. When a calculated table or column cannot be computed over the newest rows, or the
  last refresh's file does not read, the copy has no data and a note says why. A project with no cache has the last refresh's rows (it had none).
- Test: `a_row_deleted_since_the_cache_does_not_come_back`.

### G869. A renamed column of the model is read from the wrong row (2026-12-26, closed 2026-12-26)

- **What.** A **wrong answer**, in the general evaluator and with the storage engine alike. `[h]`, a column of the model that `SELECTCOLUMNS` renamed (it keeps its lineage), is looked for by its name, found, then left
  because it has a lineage (`ext_value`), and read as the model's column from the innermost row that has it: another table's. Smallest query, on any table:
  `DEFINE VAR p = SUMMARIZECOLUMNS(T[g], "n", COUNTROWS(T)) EVALUATE GENERATE(SELECTCOLUMNS(p, "h", T[g]), FILTER(p, T[g] = [h]))`. Each row should come beside itself; every row comes beside every other (14 groups: 196 rows
  for 14), and `[h]` and `T[g]` differ in the answer although the condition says they are equal. `SELECTCOLUMNS(p, "h", T[g] & "")`, without lineage, is right. Seen on 2026-12-26 by the comparisons of
  [G868](../gaps-open.md#g868-a-general-way-of-evaluating-by-blocks-2026-12-26), whose plan reads the named row; not corrected here.
- **Also.** Two columns of one lineage (`SELECTCOLUMNS(T, "a", T[c], "b", T[c])`) are taken for one: `GROUPBY(t, [a], [b], …)` says that it has two columns named `a`.
- **Left.** Read an unqualified name from the innermost row that has a column of that name, whatever its lineage, unless a measure of that name goes first; the same in `clause_col` and `group_col`. Every fast path that reads
  names on its own has the rule to follow. What Power BI answers is to be checked beside a black-box test. S to M (estimated).
- **Where.** `ext_value`, `row_value` in `crates/engine/src/preview_eval.rs`; `clause_col` in `preview_eval_window.rs`.
- **Priority.** P1: the answer is wrong and nothing says so.
- **Done (2026-12-26, branch `claude/wrong-answers-uncorrected`).** `[h]` is read in the innermost row that has a column of that name, whatever its lineage, unless a measure of that name goes first (`Engine::named_value`); `EARLIER` alike. Where a row has a
  model column twice, `T[g]` is the one that has its own name (`lineage_at`), in the plan by blocks too. `GROUPBY(t, [a], [b])` of two names of one column has two columns. The three ways of answering agree:
  `a_renamed_column_is_read_from_its_own_row`, seen failing.
- **For Desktop.** What Power BI answers to the smallest query above was not seen.

### G889. Whole numbers of a table held by a variable of the expression, or by a group, are added as decimal ones (2026-12-26, closed 2026-12-26)

- **What.** A sum of whole numbers past 2^53 is exact where the evaluator knows that they are whole: one of them is past 9 × 10^15, or the type of the iterated expression says so. It does not know the columns of a table that a `VAR` **inside** the
  expression holds, nor those of `CURRENTGROUP()`: `VAR t = SELECTCOLUMNS(T, "q", T[Qty]) RETURN SUMX(t, [q])` over 8,999,999,999,999,999 twice and 1 gives 1.8E+16, where `SUMX(T, T[Qty])` and the same table held by a variable of the query give
  17,999,999,999,999,999. Only sums past 2^53 of numbers each below 9 × 10^15 are touched, by their last digits. Found on 2026-12-26 by the tests of [G868](../gaps-open.md#g868-a-general-way-of-evaluating-by-blocks-2026-12-26), whose plan has the type of every column.
- **Left.** Note the columns of a table variable while its body is evaluated, as those of a query's are (`define_type`), and those of the group. S (estimated).
- **Where.** `iterated_type` and `static_cols` in `crates/engine/src/preview_eval_tables.rs`, `Expr::Var` in `preview_eval.rs`, `groupby` in `preview_eval_window.rs`.
- **Priority.** P3.
  - G67: Start and End of Hour over a time column are typed `datetime` → `time`. S.
  - G528: `Xml.Tables` gives the root as one row → a row for each kind of child. G532, G674: `_x0041_` in a workbook's cell stays → `A`. G632: fixed-width files, a line of dashes, fewer than five lines, touching columns. S.
  - G530: a Polish file in a French model: `Gdañsk` → `Gdańsk`, or a remark. G740: a workbook's address given to *Web*: unreadable characters → its sheets. G440: rows of PDF tables that wrap or go on to the next page. S.
- **Files, exports, commands.**
  - G479: options set by `model.set` are dropped by a save to `model.bim`; a calculated column's source is written `[Amount]` → `Sales[Amount]`. G106: a project saved as PBIX loses its load options until the next save. M, S.
  - G706: a redacted or copied project holds the older rows of `cache.abf`; rows said out of date that are not. M.
  - G646: in the HTML page, two long identifiers that share a double are one to a click, and names of days are the browser's in 14 cultures (G841 for separators: *not in 0.15.0's file*). S.
  - G53: underlying rows equal in every column are exported once → once each. G54: a gradient with a Percent maximum draws no colour in Desktop. G106: autodetect relates `Column1` of two files where Desktop does not. S.
  - G518: `model.get` tells a project's older refresh dates; a refresh that read nothing says the time of the call. G716: a table made a combo keeps its fields' first order until reopened. G476: four commands tell limits they no longer have. S.
- **Effort.** Given at each point, by its gap. **Priority.** P2: each point has its gap's own.
- **Done (2026-12-26, branch `claude/wrong-answers-uncorrected`).** The type of an iterated expression is told with the variables in reach: the columns of the tables they hold, and those of the group (`Engine::iterated_type_among`). It is asked only once a sum passes 2^53.
  The comparisons of G868 no longer allow for the difference. Test: `whole_numbers_of_a_variable_or_a_group_are_added_as_such`, seen failing.

### G904. A table read back from the folder of kept tables is larger and slower than the same one loaded (2026-12-26, closed 2026-12-27)

- **What.** Measured on three processes of the same build over the same 10 M rows (`events`, 9 columns): loaded by its query, 0.7 GB, a filter on one column and a sum in 6 to 9 ms, a limit for each cell in 21 to 24; read back from the folder that keeps tables between sessions
  ([G270](../gaps-open.md#g270-a-projects-tables-are-loaded-again-in-every-session-2026-12-23)), **2.5 GB, 38 and 52 ms**. The same with the plan by blocks: 4 and 14 ms, 5 and 25. The answers are the same. Nothing tells the user, and a second session is the usual one.
- **Why, read in the code, not tried.** `read_columns` in `crates/engine/src/preview_kept.rs` gives `Codes::Plain`, four bytes a row, and values of any kind one by one, where a load ends with packed codes and typed values.
- **Left.** Pack and type the columns read back as a load does, or write them so; a test that a table read back holds as many bytes as the same one loaded. **Bench runs must set `BICRAFT_TABLE_CACHE=0`** until then: earlier figures of drawn sets asked a second time may have been taken on such tables.
- **Effort.** S to M (estimated). **Priority.** P1: it slows every session but the first.
- **Done (2026-12-27, branch `claude/kept-tables-as-loaded`).** The folder holds the segments of codes, the numbers and the texts as the store does (`crates/engine/src/preview_kept_columns.rs`), and reading back is reading them; the older files are not
  read any more and are written again. Writing no longer unpacks the codes of the first session, which had doubled its memory too.
  - **The siblings.** The rows of a project's last refresh, calculated tables, calculated columns, DirectQuery's rows, and a loaded column whose values are told apart one by one (two zeros, amounts past 3.5 billion) ended with four bytes a row and values of any kind;
    they end as a load does (`ColData::into_loaded`). A `.pbix`, a paste and an undo did already.
  - **Measured by turns**, before and after, 10 M rows drawn with seed 480213, release builds without link-time optimisation, 4 cores, five rounds, medians, the answers the same. Second session: the megabytes held once the tables are read, the seconds to read them, the sum of eight questions in ms.

    | | Memory | Read back | Eight questions | File |
    |---|---|---|---|---|
    | `sensors` | 599 → **324 MB** | 1.04 → **0.71 s** | 157 → **124 ms** | 262 → 226 MB |
    | `staff` | 270 → **156 MB** | 0.36 → **0.30 s** | 218 → 223 ms | 112 → 86 MB |
    | `events` | 1,082 → **608 MB** | 3.10 → **2.21 s** | 376 → **260 ms** | 536 → 409 MB |
    | the `.pbix` of `sensors` | 100 → 98 MB | 0.04 → 0.04 s | 130 → 126 ms | none |

    `staff` and `events` load too fast from their CSV files to be kept (0.9 and 11 s): their queries were given a step computed row by row for these figures. First session: as long to load (within 1 %), memory 533 → 380, 411 → 200 and 746 → 697 MB, and 169 → 130, 215 → 224 and 337 → 293 ms.
  - **What is slower**: by turns again, the new build takes the same time loaded, written or read back, that of the old one when nothing is written; but two of the questions looked at were faster by 12 and 25 % on the codes the old writer
    had left unpacked, in the first session as in the second ([G915](#g915-two-kinds-of-question-are-faster-over-codes-that-are-not-compressed-2026-12-27-closed-2027-01-01)).
  - The 3.5 times of the entry, 9 columns of another drawing, were not measured again; bench runs may keep `BICRAFT_TABLE_CACHE=off`, so that a load stays a load.
  - Tests, seen failing on each way: `a_table_is_held_as_a_load_holds_it_whichever_way_it_comes` (fifteen kinds of column), `the_rows_of_a_source_are_held_as_a_load_holds_them`, `a_damaged_table_of_many_rows_is_refused_or_whole`.
    `BICRAFT_TABLE_READ_BACK=1` runs any test on tables written and read back; `cargo xtask heavy` runs all the engine's so ([ci.md](ci.md#the-tables-of-a-second-session)).
- **Left elsewhere.** A project's refreshed rows are still held value by value beside their columns ([G916](#g916-the-rows-of-a-projects-last-refresh-are-held-twice-once-value-by-value-2026-12-27-closed-2026-12-28)).

### G907. New members of a period are miscounted by the engine as it is, where members and periods are many (2026-12-27, closed 2026-12-27)

- **What.** A **wrong answer** that nothing tells, in the engine users have. The usual measure of new customers, `COUNTROWS(FILTER(VALUES(Claims[Policy id]), CALCULATE(MIN(Claims[Declared on]), ALL('Calendar')) >= MIN('Calendar'[Day])))`, by month: on 10 M claims of
  1,199,712 policies over 516 months, 513 months are wrong, most by some tenths of a percent (9,391 for 9,386, 9,929 for 9,971). With `<=` in place of `>=` the count is several times off (77 for 419). By year the same measure is right.
- **Checked.** Each policy's first day was asked of the engine (both ways of evaluating agree on it) and the policies counted by the month of that day, outside the engine: the plan by blocks (`BICRAFT_BATCH=1`) is right on the 516 months, the engine as it is on 3. The same
  figures on 1 thread and on 4, with the engine of `next` of 2026-12-27 and with that of `claude/engine-rows-memory`. Right on the three other models of claims asked (1 M rows and 516 months; 10 M rows and at most 72 months).
- **To see it again.** `engine-bench unseen gen --kind claims --seed 799911 --rows 10000000`, question `Q newback` of `oracles/open-bench/blocks_page.py`, asked with and without the plan.
- **Where to look (not traced).** `passing_value` and `member_numbers` in `crates/engine/src/preview_eval_members.rs`: the members of a cell come as bits where cells and members are few and as a list (`Acc::Sparse`) past that, which would tell the month from the year; what the
  list holds may not be the numbers that `member_numbers` goes by.
- **Left.** The cause, its correction, and a test with members and periods enough for the list. What other measures of this form (last day, returning members) give there. M (estimated).
- **Priority.** P1: the answer is wrong and nothing says so. The plan by blocks, once it is switched on, does not have it.
- **Done (2026-12-27, branch `claude/new-members-miscounted`).** The cause: a cell's members come from a distinct count, as a bitmap for each cell, or as lists once the bitmaps of every cell would take over 64 MB. Over a compressed column both tell the members by
  data id, not by code (`Distinct::ids`, `SparseDistinct::ids`). `passing_node` put the numbers of the members (their first day) in the order of the ids for bitmaps alone: a member of a list was compared by the day of another one, a few places further in the dictionary.
  Both are now read so (`preview_eval_members.rs`, eight lines), and a column unpacked since keeps its way instead of leaving it.
  - **Since 0.15.0**, 0.15.1 and 0.15.2 too: the measure's fast path (aa0e40d6) and the lists by data id (2a571f9f) are both of 2026-12-24, after 0.14.0, which has neither. Seen in a build of the release commit of 0.15.0 (35f58e75): the same wrong figures, digit for digit, as `lead-merge-1225c`.
  - **For whom.** A count of the members that pass a comparison, `COUNTROWS(FILTER(VALUES(c), …))`, or `DISTINCT(c)`, where one side is the same for a member whatever the cell and the other is the cell's or a constant: new, returning and lost members, the last day, members above a limit. Only where
    **members × cells is over 537 million**, the cells being the product of the numbers of values of the grouping columns, a blank included in each: from 8.8 million members by the month over 5 years, 294,000 by the day over 5 years, 147,000 by the day over 10,
    87,000 by the month over 5 years and 100 stores. Below, right. A card, a year or a month alone of fewer members is right, so a total and its details do not agree.
  - **By how much**, on orders drawn for it and counted apart (numpy), 300,000 customers, 2 M orders, 5 years. It depends on the order of the rows, since a member's neighbours in the dictionary are those met beside it:

    | | Rows in the order of the days | Rows in any order |
    |---|---|---|
    | New by day | 85 days of 1,826 wrong, 1 % at most | 1,824 wrong, 165 % off in the middle, 505 % at most; 826,823 new customers in all for 300,000 |
    | Last seen by day | 1,749 of 1,825, 6 %, 350 % | 1,818 of 1,822, 105 %, 506 % |
    | New by month and store (120) | 106 of 7,200, 3 % at most | 7,043 of 7,200, 94 %, 438 % |
    | Returning by month and store | 102 of 7,080, 1 % at most | 7,043 of 7,080, 28 % too few, 97 % |
    | New by month (2 MB of bitmaps) | right | right |

    On the 10 M claims of this entry: 513 months of 516 for new members (4.5 % in the middle, 77 % at most), 511 with `<=` (0.25 %, 99 %), 500 for the last day (23 %, 300 %). After: on the drawn orders every figure of the four models asked is the one counted apart; on the claims, the figures this entry gives as right, and months that add up to the 1,199,712 policies.
  - **Its siblings, all looked at.** The other readers of the lists turn the ids into codes already (`listed`: the values of a cell, the end of a column, few ranks, members without rows) or only count them (distinct counts, one cell or several, running). `EXCEPT` of two periods, `TOPN` of members, `CALCULATE` over the members kept
    and a distinct count under a limit do not take this path; each is asked in the test, by month, day, month and product, with subtotals and under a filter, one thread and four, and is right with and without lists.
  - **Tests.** `members_of_cells_too_many_for_bitmaps_answer_as_the_general_evaluator`: 26 of its questions fail without the correction. The random comparison of a page fails too, on seeds 300030 and 400050, which it keeps.
  - **Why no random comparison had seen it, and what they ask now.** (1) No small model passes 64 MB: a bound of the evaluator past which another way is taken is now `bound(real, lowered)` (`preview.rs`), and every question of the random comparisons is also asked with all of them lowered (`Way::Large`). (2) The general evaluator, asked first, left the columns
    unpacked for the rest of the session, so that the fast paths hardly ever read data ids: the columns are compressed again after it (`compress_again`).
  - **The bounds crossed now, none of them before by a random comparison** but where told: bitmaps of a distinct count (64 MB; a few tests alone), histograms (4 M places; the same), values of each group as bitmaps, codes of a filter made a grouping (8,192) and groups folded together (16,384), sums by value (16,384 groups, 1 M values), blanks counted by code (1 M),
    combinations of a cell (4,096 places), relationships both ways (65,536 groups, 1 M totals), a filter shared by a family of cells (16,384), cells evaluated one by one (4,096, in two places) and their keys (16 M), conditions kept by combination (4,096), cells of an iterator (4 M; its tables apart), terms of a product (4 M and 4,096), pairs of made columns (65,536),
    names of the first rows (16,384, in two places), values folded by member (1 M), rows iterated in the cells (16 M), limits by cell (65,536), days and places by cell (1 M, 4,096), texts of a program by blocks (65,536), cells scattered over the rows (2 M), iterators shared (4,096 cells, 1 M contexts).
  - **Found by them: nothing in the evaluator's other bounds.** Twelve new seeds of 2,400, from 907001 to 11907837, each over seven comparisons (every fast path, the measures of a page, other days, conditions up to a value of the cell, ranks among kept members, the first rows of a grouping, a query's own tables), six seeds on one thread and six on four: 83 runs of 84 agree. The other showed a fault of another kind, without the lowered bounds, corrected here (G920).** What is still never crossed is [G919](../gaps-open.md#g919-bounds-of-the-parallel-loops-and-of-the-scans-that-no-random-comparison-of-the-engine-crosses-2026-12-27).
  - **Speed**, by turns (new, before, new again; seven rounds, medians, 4 threads, release builds): the 30 questions of the model above and four of this form, 1,709, 1,705 and 1,712 ms in all; those of `orders`, seed 907907, 5 M rows, 461, 465 and 462. No question is slower by over 10 % in both processes of the new build, but one of 0.4 ms, which 101 rounds give at ×0.88.

### G920. The first rows of a table show a group that a role takes away (2026-12-27, closed 2026-12-27)

- **What.** A **wrong answer** no published version gives. Under a role that keeps some rows of a dimension and not its blank row, the first rows of a grouping by that dimension (`TOPN(502, SUMMARIZECOLUMNS('Date'[Date], Category[Name], "v", …), 'Date'[Date], DESC, …)`, what a table visual asks) had a
  blank member for the facts without a match; the whole grouping, every other path and the general evaluator leave it out. The total was right.
- **Why.** Where the rows of the first groups are read alone ([G746](../gaps-open.md#g746-the-first-rows-of-many-groups-what-is-left-2026-12-24), b8f31abf of 2026-12-25, after 0.15.0 and in neither 0.15.1 nor 0.15.2), the members of the dimensions are not listed, and nothing told that the roles take one away.
- **Done (2026-12-27, branch `claude/new-members-miscounted`).** The rows are not read alone when a grouping column is of a table a role restricts and leaves without its blank row (`Engine::loses_blank`). Found by one of the twelve seeds of [G907](#g907-new-members-of-a-period-are-miscounted-by-the-engine-as-it-is-where-members-and-periods-are-many-2026-12-27-closed-2026-12-27);
  `the_first_rows_of_a_grouping_are_those_of_the_whole` keeps it (10907815), seen failing. A reader held to such a role loses the speed of that path there, not measured.



### G941. A crash in `pthread_detach` on Linux, from the thread that evaluates Power Query (2026-12-28, closed 2026-12-28)

- **What.** One run of the engine's library tests ended on a segmentation fault (exit 139) after 285 tests, those of DirectQuery's groupings under way. The kernel's log gives the thread, `bicraft-m` (`crates/data/src/m/folding.rs`), and the address of the instruction, `pthread_detach` + 0x20 of glibc 2.39 (Ubuntu 2.39-0ubuntu8.13).
- **Cause, read from the bytes the log gives, not reproduced.** The function marks the thread as detached, then reads its record once more. A thread that ends between the two frees its stack, where the record is. Rust calls it when a `JoinHandle` is dropped without `join`. Which handle `bicraft-m` dropped was not found: the
  candidates are the helper threads of the connectors, and of `par.rs`, `xml.rs` and `check.rs`. The code of the tests' binary was mixed (its libraries came from another worktree), which does not explain a fault there.
- **How often.** Once. The 1 whole runs that followed on clean builds of the same code did not meet it.
- **Left.** Find the handles dropped on the way of a query and `join` them, or have the thread end after its handle is dropped; a loop of short queries over a fake server should show it. A program may meet it too: nothing in it belongs to the tests. S to M.
- **Effort.** S to M (estimated). **Priority.** P2: a crash, very seldom.
- **Found (2026-12-28, branch `claude/rare-crash`).** A known fault of the GNU C library before 2.43 ([bug 19951](https://sourceware.org/bugzilla/show_bug.cgi?id=19951); the version of the correction is what other projects report, its release notes were not read). The "Left" above is what was known before.
  - **Which handle.** `ureq`'s: a request with a time limit looks the server's name up on a thread it lets go at once, which takes the name of the one that starts it. In the 236 tests of DirectQuery, all 7,725 threads `bicraft-m` let go were these; with each `pthread_detach` held for 2 ms, 7,511 had ended before it.
  - **Why the stack is gone.** The library keeps 40 MB of ended stacks. The end of an evaluation, whose stack is 256 MB, empties them: with the thread that lets go stopped at the instruction, a neighbour of 64 or 256 MB gives the fault with the library's own settings, one of 2 or 16 MB does not.
  - **Made to come again**, by a small program of our own, not by BIcraft: stopped there, at `pthread_detach` + 0x20 each time, the address of the kernel's log; left to itself on one core with 64 threads that let others go and no stack kept, in three runs of three, after 0.1 to 1 million threads, and later once in two at + 0x20.
    On four cores with the library's settings, 1.14 million threads gave none. Four runs of the 236 tests side by side, no stack kept, gave none either.
- **Done.** Threads nobody waits for are started by `bicraft_env::threads` and end after their handle was dropped; ended threads of a list are joined. `ureq`'s lookup is replaced by one that does so (`authority::Lookup`), for every HTTP client. The other handles dropped in the connectors, the engine, the servers, the apps and the fake servers of the tests follow.
  - **Counted again**, the same 236 tests, each `pthread_detach` held for 2 ms: 13,610 of 15,902 threads had ended before it, none of 15,900 now.
  - **The small program again**, twelve runs of a minute each way, on one core each and no stack kept: nine end on the fault as threads were let go before, none as they are now (11.6 million threads).
  - **Tests.** `a_thread_ends_after_its_handle_is_dropped` holds a thread's handle and looks whether it ends, by a panic too; `only_the_ended_are_joined`. The fault itself is not in a test: it takes minutes and a crash of the process.
- **Others.** The other libraries that let threads go (`rayon-core`, `blocking`, `async-io`, `egui-wgpu`, `accesskit_unix`) start threads that wait for more work; read in their sources, not measured.
- **Not looked at.** The C libraries of macOS and of the container image (musl). `valgrind` and the sanitizers were not run: the cause was found without them.

### G706. The rows a project keeps, outside a save as PBIX (2026-12-24, closed 2026-12-28)

Found while the PBIX of a project got its newest rows ([G638](#g638-a-project-with-an-older-desktop-cache-becomes-a-pbix-of-old-rows-2026-12-24-closed-2026-12-24)).
A PBIX has the newest rows known; the open project, its copies and its next refresh know less of them.

- **Shown as out of date although they are not.** After a column was renamed or a calculated column changed, the session leaves
  the table's kept rows aside and asks for a refresh (`OwnData::fresh`, `crates/engine/src/refresh.rs`, compares the whole
  definition), where a PBIX saved then has them. A project saved as another one leaves them behind (`kept_data::carry`).
- **Dropped.** A refresh of some tables alone drops the kept rows of the others whose definition changed so; when Desktop's
  `cache.abf` was the newer data, it starts a file that holds the refreshed tables only.
- **Not shown.** After such a refresh the session reads no other table from the cache, though it holds them: a table over a
  database says it has no rows, and a PBIX saved then has them (`Ctx::stored`, `crates/engine/src/preview.rs`).
- **Older in copies.** `file.redact` of a project has the rows of the last refresh since 2026-12-26 (branch `claude/wrong-answers-files`:
  `a_redacted_copy_has_the_rows_of_the_last_refresh`); those of `cache.abf`, said so, when they cannot be written into it. A project saved
- **Older in copies.** (`file.redact` of a project has the newest rows since 0.15.2, [G877](#g877-a-redacted-project-has-the-rows-of-an-older-refresh-2026-12-26-closed-2026-12-26).) A project saved
  as another project has the older cache beside the newer kept rows: BIcraft shows the newer, Desktop the older.
- **Rows replaced in an open project are not those answered** (seen 2026-12-28, not corrected). On a project with a `cache.abf`, `table.import` with `replace: true` says `replaced`, and `EVALUATE` of the table in the same session still gives the rows of the cache (`data_source: cache.abf`), without a word. Not tried: after a save, and in the app.
- **How.** The evaluator, `carry` and the refresh take the rows of a table as `Kept::of` does (`crates/engine/src/kept_rows.rs`, the note
  `rows_of`): data columns by their source, calculated columns computed when read; a table the file does not hold comes from the
  cache.
- **Not settled here.** That Power BI Desktop shows the older `RefreshedTime` of a table's rows as its last refresh.
- **Effort.** M. **Priority.** P2.
- **Closed (2026-12-28, branch `claude/project-rows`).** One rule says which rows are the newest of each table of a project
  (`crates/engine/src/newest_rows.rs`, [data-sources.md](../formats/data-sources.md#bicraft-data-snapshot-bicraft_datastore), *Which rows are read*), and
  the evaluator, the refresh of some tables, `file.save_as` to a project and to a PBIX and `model.data_state` ask it: the newer file that has the
  rows of the table's present query, else the older one, else the query itself, else `cache.abf`'s, said to be older.
  - Rows replaced (`table.import`, `table.enter_data`, an edited query, Close & Apply, a formula) are those answered at once, after an
    undo, a save and a reopening, as in the same project without a cache and in a PBIX, by both evaluators.
  - A renamed table or column and a changed formula keep the rows of the last refresh; a refresh of some tables keeps the others' and computes
    again what reads those it read; the others come from `cache.abf`.
  - A project saved as another one has the newest rows in its `cache.abf`, the file Desktop reads.
  - A redacted copy of a project whose table was given other rows had the former ones, those of `cache.abf`, too: it has the new ones, or none
    when their query reads files or a source (`crates/engine/src/redact_rows.rs`).
  - Rows older than the model are named in `older_rows` and `warnings` (`dax.evaluate`, `table.rows`, `report.render`), in the state and in the status
    bar, until the refresh.
  - After a refresh of one table, a calculated table made from it, in the same project, kept its former values: a wrong answer the random test found.
  - What is left is [G978](../gaps-open.md#g978-rows-older-than-the-model-what-a-pbix-and-power-bi-desktop-leave-open-2026-12-28).

### G940. The columns of an import are made ready one after the other in the programs (2026-12-27, closed 2026-12-28)

- **What.** `Engine::ready_together` (`crates/engine/src/preview_eval_readied.rs`) makes the columns of an import that a question names side by side ([G927](../gaps-open.md#g927-an-imported-column-made-ready-when-a-question-reads-it-what-is-left-2026-12-27)), unless the memory pool has a limit.
  `bicraft-cli` and `bicraft` set one when they start, three quarters of what the machine has (`bicraft_mem::follow_system`), so the condition never holds there: each column is made when it is read, on every thread, one after the other. The tests, whose pool has no limit, see them made together.
- **How it was found.** By reading, on the way to [G852](../gaps-open.md#g852-a-file-opened-cold-what-is-left-2026-12-26), whose columns of a compressed file are read together under a limit too: as many as a quarter of the budget holds, reserved first (`small_beside`). Not corrected, not measured: no answer is wrong.
- **Done (2026-12-28, branches `claude/first-answer-raw` and `claude/first-to-load`).** Under a memory limit the columns of a question are made side by side too, the longest first: each that has room for eight times what it holds beside those before it, not all of them or none. The others are made when they are read
  (`that_fit`, whose test says which). The programs, whose limit is three quarters of the machine's memory, thus make them together, but when the memory is nearly full.

### G966. The Desktop session before 0.16.0 (2026-12-28, closed 2026-12-28)

- **What.** Some seventy-five entries of this file wait for something that only Power BI Desktop shows, and nobody could run it for the lots of December. [desktop-session.md](../dev/desktop-session.md) puts together what a release depends on and what a report meets most.
- **Done** (branch `claude/desktop-pack`). `cargo xtask desktop-session make DIR` writes a project, a `.pbix` of 1,000,000 rows, the questions as query tabs and as text, and a form; `again DIR` puts blocks of ours into the file Desktop saved; `check DIR` reads the form, or what `replay.ps1` recorded,
  compares each answer with BIcraft's and says what it means. Three openings. Both files hold blocks that say their checksum and blocks read at once ([G950](#g950-blocks-that-say-their-checksum-and-blocks-read-at-once-to-be-opened-in-desktop-2026-12-28-closed-2027-01-01)).
- **The sitting** was done on 2026-12-28 with Power BI Desktop 2.161.851.0: [what it said](../dev/desktop-session.md#done-on-2026-12-28), with each answer in its gap. Not done: publishing to the service.
- **Not in it, and why**: the list at the end of [the page](../dev/desktop-session.md#what-is-asked-and-why).
- **Where.** `xtask/src/desktop_session/`: `model.rs` (the tables), `questions.rs` (the DAX, BIcraft's answers, the others foreseen), `pages.rs` (what is looked at), `answers.rs` (the form and the comparison).

### G984. The matrix in Power BI Desktop: one field a role, and no name over a lone measure (2026-12-28, closed 2026-12-28)

- **What.** Seen in Desktop 2.161.851.0, on reports BIcraft wrote with its own matrix. With a second measure in Values, Desktop refuses to draw it: too many fields for the role. With one measure and no field in Columns, the header over the values says "(Blank)" instead of the measure's name; the values are right. BIcraft drew both well.
- **Why.** The conditions the visual declares gave every role one field at most, the pack's rule, though the matrix draws 8 levels a side and 32 values: Rows and Columns had the same limit. And where no field is in Columns, Power BI gives the measure itself as the columns' only level, which was read as a member without a name.
- **Done** (matrix 1.0.5.0). The conditions allow what the visual draws; a level whose source is a measure is not a member's. `a_matrix_asks_for_every_level_and_value_it_draws` and the case `alone` of `the_packaged_matrix_runs_under_node` fail on the code before. Seen in Desktop again afterwards: one measure, two measures, two levels of rows with a year and two measures, each with its names and totals.
- **Where.** `crates/engine/src/table_pack/matrix.rs`, `matrix_visual.ts`.


### G926. What evaluates DAX in the product and still asks the old evaluator with the plan switched on (2026-12-27, closed 2026-12-27)

Off by default (`BICRAFT_BATCH=1`): no user sees it. The callers are listed in [Who asks](batch-evaluation.md#who-asks); queries, calculated tables and columns, the Data view, roles and the values of visuals ask the plan first. Left, each with what it needs:

1. **A visual's filters by a measure, its first N and the first rows of a long list** (`outer_ctx`, `top_n`, `preview_eval_first.rs`): the values of a measure for the members of a column are `cells_by_plan`, called before the members are kept.
2. **Format strings of a visual** (`preview_eval_formats.rs`): `Wanted::format` asks one cell after the other. Its cells, listed first, are one call of `cells_by_plan` with a third `Item`, the format of a measure (the node of [Calculation groups](batch-evaluation.md#calculation-groups) knows it).
3. **`ORDER BY` and `START AT`** by an expression that is no column of the answer (`dax_query.rs`): one more column over the answer's rows, planned with the query, hidden from the answer.
4. **Functions of visual calculations** (`Evaluator::function` in `preview_viscalc.rs`): a scalar function over values, for which the plan's kernels stand.
5. **Inside the plan**: `common` (arguments of `CALCULATE` that read no row and no cell), `T::Fixed` (`ALL` as a table) and `X::Asked` (a function without a kernel) run the evaluator's code on constants or once for each different value. They leave its file, as the functions of whole tables did, or it stays for them.

- **Then** the evaluator is only the reference of the tests, and can move there.
- **Priority.** P2: after the switch, before the old evaluator leaves the product. M (estimated).
- **Closed on 2026-12-27 (branch `claude/one-engine-callers`).** Each of the five asks the plan, for all its cells at once, and so do those the list did not name: `preview.rs` with its own evaluation of a row after the other (first rows of a long table, more combinations than are evaluated one by one, the range of a continuous axis), the parts of a condition that the store judges, whether a
  role lets the row of blanks pass, variables of a query. The functions of values, the effects of filter arguments and statistics of listed values are in files that both call, without a copy ([who asks](batch-evaluation.md#who-asks)).
  Who enters the evaluator from outside is counted in builds with debug assertions (`preview_eval_entered.rs`); `nothing_a_visual_shows_asks_the_evaluator_by_blocks` and `nothing_the_product_evaluates_asks_the_evaluator_by_blocks` hold it at zero.
- What the plan refuses still goes back to the evaluator: the five causes of [G868](../gaps-open.md#g868-a-general-way-of-evaluating-by-blocks-2026-12-26), memory under a small cap ([G932](#g932-the-plan-by-blocks-needs-more-memory-than-the-evaluator-under-a-small-cap-2026-12-27-closed-2026-12-28)) and the reasons of
  [G933](#g933-questions-that-the-plan-by-blocks-leaves-beside-its-five-causes-2026-12-27-closed-2026-12-28). [What the evaluator's leaving takes](batch-evaluation.md#what-leaves-with-the-evaluator), file by file.

### G908. Two answers of the plan by blocks that are not the general evaluator's (2026-12-26, closed 2026-12-28)

Off by default: no user sees them. The first two were found on `claude/engine-rows-memory`, not made there. The first is corrected; the others are left.

**1. The last value of `LASTNONBLANKVALUE` was an error when another day's was: corrected** on 2026-12-27, branch `claude/no-question-refused`. The days are asked first as before, whether each has a value alone, which is fast; where one of
them is an error, errors are kept as values and only that of the day chosen is told (`T::Instead`, `first_not_blank` in `crates/engine/src/preview_eval_batch_refer.rs`). The same for `FIRSTNONBLANK`, `LASTNONBLANK` and `FIRSTNONBLANKVALUE`; past two of them one in another the error of any day is told as before. The query
found (model 900001008) is in `faults_found_stay_corrected`.

**2. A group whose key is zero is told as −0.**

- **Since 2026-12-27 not counted as unlike**: the comparison took the two for one number in a cell, yet put the rows in the order of their texts, where they are two. What is shown is as below.

- **What.** Zero and minus zero are one group; the general evaluator and the engine as it is show the key of the group as 0, the plan (`BICRAFT_BATCH=1`) as −0, the zero of another of its rows. Seen on a `GROUPBY` by a quotient (`DIVIDE(IF(…), Sales[Weight], 0)`): the rows, the
  counts and the sums are the same. Off by default: no user sees it.
- **Found** on 2026-12-26 by the random comparisons of [G868](../gaps-open.md#g868-a-general-way-of-evaluating-by-blocks-2026-12-26) (`a_plan_answers_as_the_general_evaluator`, `BICRAFT_FUZZ_SEED=364990`, 2,400 questions: model 364990068, query 6), on the joined tree of before
  `claude/engine-rows-memory` as after it: not made by that branch, and not corrected there.
- **Left.** The key of a group is that of its first row in the evaluator's order, or every zero is made plain where a number is computed. S (estimated).
- **Where.** The numbers of the groups in `crates/engine/src/preview_eval_batch_cols.rs`.
- **Priority.** P2, both: before the plan is switched on.
- **Closed 2026-12-28, branch `claude/engine-reunion`.** A zero loses its minus where a value is told (`V::out` of the plan, `Cell::of` of `dax_answer.rs`), so that a group is told by one zero whichever of its rows comes first: `a_zero_is_told_without_a_sign`, seen failing.

### G871. The hour of a moment with a fraction of a second (2026-12-26, closed 2026-12-28)

- **What.** `HOUR`, `MINUTE` and `SECOND` round a moment to the nearest second first (`seconds_of_day`, `crates/engine/src/preview_eval_text.rs`), but hold the last half second of a day in that day. Smallest query:
  `EVALUATE ROW("h", HOUR(TIME(13, 59, 59) + 0.7 / 86400))` gives 14. On a column that holds 13:59:59.7, `HOUR` is 14, `MINUTE` 0 and `SECOND` 0, while `FORMAT(…, "hh:nn:ss")` writes 13:59:59; at 23:59:59.7 they give 23, 59 and 59. So a
  sum by hour puts one row in some 7,200 under the next hour. SQL engines cut the fraction off.
- **On the real set (2026-12-27).** At least 213 of 9.6 M rows are counted under another hour than three other engines say, by the totals of each hour; with their moments rounded as `SECOND` does, some ten rows still differ, not explained. The parts of a moment ([G903](../gaps-open.md#g903-a-column-is-held-whole-the-first-letters-of-a-text-or-the-hour-of-a-moment-are-made-row-by-row-2026-12-26)) hold
  both the second written and the one rounded: either choice can be made.
- **How it was found.** The first run of the composed questions ([G870](../gaps-open.md#g870-questions-composed-at-random-what-they-showed-of-the-engine-2026-12-26)) over the register of the scenes, whose moments have microseconds: the sums by hour differ from those of three other engines at the sixth digit.
- **Left.** What Power BI Desktop answers was not observed: the query above, then the column. If it cuts, the three functions are to cut as well; if it rounds, `FORMAT` is the one to look at. The bench does not ask the hour or the minute
  of a moment with fractions until then (`fractions` in `xtask/src/engine_unseen/compose.rs`).
- **Asked of Power BI Desktop 2.161.851.0 (2026-12-28, [the session](../dev/desktop-session.md#done-on-2026-12-28)).** The hour of 13:59:59.7 is **13**: `HOUR`, `MINUTE` and `SECOND` **cut**. And `FORMAT` **rounds**: it writes 14:00:00 for the same moment, where BIcraft cuts. Each is the reverse of BIcraft, for a value and for a column. **To correct**, both.
- **Effort.** S, once observed. **Priority.** P3: moments with fractions are rare in a report.
- **Closed 2026-12-28, branch `claude/desktop-values`.** `HOUR`, `MINUTE` and `SECOND` cut the fraction and `FORMAT` writes the nearest second, by both engines, for a value, a column and a part of a column ([the rule](../formats/dax-functions.md#moments-with-a-fraction-of-a-second)). A moment is read to the
  nearest millisecond first, a double seldom holding a second exactly. `parts_of_a_moment_are_cut_and_its_text_is_rounded`, seen failing. The last half second of a day, a text made by `&` and what visuals write are asked in [G988](#g988-numbers-moments-and-filters-what-the-next-desktop-session-is-to-tell-2026-12-28-closed-2026-12-29).

### G914. `RANK` over amounts that a double does not tell apart (2026-12-27, closed 2026-12-28)

- **What.** `RANK(SKIP, p, ORDERBY([a0], DESC))` where two rows have `[a0]` 90,000,000,000,000.0002 and 90,000,000,000,000.0001, sums of a column of Currency: the general evaluator and the engine as it is give rank 1 to both and 3 to the next; the plan by blocks
  ([G868](../gaps-open.md#g868-a-general-way-of-evaluating-by-blocks-2026-12-26)) gives 1, 2 and 3. `RANKX` gives 1 to both in the three of them. The difference of the two sums is told exactly by all. Amounts from some 900 billion on are concerned, when they are less than a double's step apart.
- **Which is right.** Read, not seen on the engine: Currency is a whole number of ten-thousandths, so that two different amounts are two ranks, as the plan has it for `RANK` and nothing has it for `RANKX`.
- **Found** by the random comparisons, `BICRAFT_FUZZ_SEED=4063974`, `BICRAFT_FUZZ_CASES=2400` of `a_plan_answers_as_the_general_evaluator` (model 4063974093, `wider`, query 1); the code before branch `claude/numbers-by-their-values` answers the same. Not corrected here.
- **Left.** The query beside Desktop on a synthetic model; then one order for amounts in `RANK`, `RANKX` and the sorts. S to M (estimated).
- **Priority.** P3: such amounts are rare.
- **Closed 2026-12-28, branch `claude/engine-reunion`.** One rule for all: amounts are compared as doubles by `RANK`, `RANKX`, `=` and the sorts of the three evaluations. The first key of `TOPN` alone tells them apart, in the three as well. Whether Microsoft's engine tells such amounts apart is written nowhere: it is asked in [G942](gaps-done.md#g942-what-only-power-bi-desktop-can-say-of-the-answers-of-the-engine-2026-12-28-closed-2026-12-31).
- **Asked of Power BI Desktop 2.161.851.0 (2026-12-28, [the session](../dev/desktop-session.md#done-on-2026-12-28)).** Ranks 1, 2 and 3 by `RANK` **and by `RANKX`**: amounts are compared as whole numbers of ten-thousandths, where the rule above has doubles.
- **Closed 2026-12-28, branch `claude/engine-reunion`.** One rule for all: amounts are compared as doubles by `RANK`, `RANKX`, `=` and the sorts of the three evaluations. The first key of `TOPN` alone tells them apart, in the three as well. Whether Microsoft's engine tells such amounts apart is written nowhere: it is asked in [G942](#g942-what-only-power-bi-desktop-can-say-of-the-answers-of-the-engine-2026-12-28-closed-2026-12-31).
- **Asked of Power BI Desktop 2.161.851.0 (2026-12-28, [the session](../dev/desktop-session.md#done-on-2026-12-28)).** Ranks 1, 2 and 3 by `RANK` **and by `RANKX`**: amounts are compared as whole numbers of ten-thousandths, where the rule above has doubles.
- **Corrected 2026-12-28, branch `claude/desktop-values`.** One rule for all, the other one: two amounts are compared by their ten-thousandths by `RANK`, `RANKX`, `=`, `<`, the sorts, `TOPN` and the windows, by both engines; beside another number an amount is a double. What reads amounts as doubles does so up to 225 billion, where a double tells
  each from the next, and leaves the larger ones to the exact way. `amounts_are_told_apart_by_their_ten_thousandths`, seen failing. A visual's own sort of a measure's amounts still goes by doubles.

### G924. A window that names no relation has two answers inside an iterator (2026-12-27, closed 2026-12-28)

- **What.** A **wrong answer** that nothing tells, in the engine users have. `WINDOW`, `OFFSET`, `INDEX`, `RANK` and `ROWNUMBER` without a relation go over `ALLSELECTED` of the columns they are ordered and parted by ([Microsoft's page](https://learn.microsoft.com/dax/window-function-dax)). Inside an iterator `ALLSELECTED` goes back to
  the iterator's rows; this one does so only if the word `ALLSELECTED` is written somewhere in the question or its measures. On seven quantities under 3, of thirteen:
  `EVALUATE ROW("v", SUMX(FILTER(VALUES(Sales[Qty]), Sales[Qty] < 3), COUNTROWS(WINDOW(1, ABS, -1, ABS, ORDERBY(Sales[Qty])))))` gives 91, seven times thirteen; with one more column, `"w", COUNTROWS(ALLSELECTED(Sales[Tag]))`, `[v]` is 49.
- **Which is right.** 49 by the rule for `ALLSELECTED`: read, not seen on Desktop, which is to be asked.
- **Why.** `Engine::shadow` is set from `measure_facts().allselected` (`crates/engine/src/preview_eval.rs`), which looks for the name of the function; a window without a relation does not count as one.
- **Found** on 2026-12-27 by the random comparisons of [G868](../gaps-open.md#g868-a-general-way-of-evaluating-by-blocks-2026-12-26) (family `windows` of `preview_eval_batch_refused_tests.rs`). The plan by blocks answers as the general evaluator, both ways (`implied` relation in `preview_eval_batch_windows.rs`), so it is to change with it. Not corrected here.
- **Left.** Desktop's answer; then a window without a relation counted as an `ALLSELECTED`, in both. S (estimated).
- **Priority.** P2.
- **Closed 2026-12-28, branch `claude/engine-reunion`.** A window that names no relation counts as an `ALLSELECTED` wherever it is written, as [Microsoft's page](https://learn.microsoft.com/dax/window-function-dax) has it (`goes_back` in `preview_eval_window.rs`): the question above gives 49 with or without the other column, in the engine users have too.
  `a_window_without_a_relation_goes_over_the_iterators_rows`, seen failing. Power BI Desktop 2.161.851.0 answers so ([the session](../dev/desktop-session.md#done-on-2026-12-28)): 4 on its small case, over the values of the iterator.

### G933. Questions that the plan by blocks leaves, beside its five causes (2026-12-27, closed 2026-12-28)

- **What.** Everything that evaluates DAX asks the plan when it is switched on ([G926](#g926-what-evaluates-dax-in-the-product-and-still-asks-the-old-evaluator-with-the-plan-switched-on-2026-12-27-closed-2026-12-27)). Over the tests of five crates, it leaves questions for reasons that are not in [What stays](batch-evaluation.md#what-stays-with-the-evaluator):
  - length and depth: expressions, tables and measures nested past 96 levels, where the evaluator follows 160; measures that read one another past a million expressions; a long chain whose types calculation items tell;
  - functions: `ISNUMERIC`, `ISINTEGER`, `ISDECIMAL` beside those of the five causes, `USEROBJECTID`, `AMORDEGRC`, `APPROXIMATEDISTINCTCOUNT`, `SAMPLECARTESIANPOINTSBYCOVER`, a chain of comparisons;
  - calculation items: one within itself, measures under too many of them, the selected measure where there is none;
  - shapes: `TOPN` without an order, `SUMMARIZE` with `ROLLUP` read by another function, `RELATED` where a relationship may be turned on and no row leads there, a column's variation as an argument of `CONTAINS`, `EARLIER`, `SUMMARIZE` or `GROUPBY`;
  - questions that are errors for the evaluator too, which says why: a scalar where a table is due, a table as a value, a date of the year's end that does not exist.
- **Answered otherwise than by the evaluator, which of the two is right not looked for** (there before branch `claude/one-engine-callers`; found by running the evaluator's own tests with the switch on, 2026-12-27; the random comparisons draw no such data):
  - texts of which one is empty, in a dimension with facts without a match: `CALCULATE(COUNTROWS(F), FILTER(ALL(D[Word]), ISONORAFTER(D[Word], MAX(D[Word]), DESC)))` is 604 by the plan and 564 by the evaluator; the same members are listed by both, the facts differ (`preview_eval_once_tests.rs`);
  - a column that holds NaN: `SUMX(FILTER(ALLSELECTED(D), MIN(D[Real]) >= D[Real]), D[Key])` is 1,047 and 17,955 (same file);
  - the blank row of a table, one more by the plan: `CALCULATE(COUNTROWS(A), FILTER(ALLSELECTED(A), (A[Key] <= MAX(F[AKey])) || (A[Key] <= MAX(F[AKey]))))` (`preview_eval_rowkeys_tests.rs`);
  - an amount too large that the evaluator tells as an error and the plan does not (`every_way_gives_the_same_error_for_the_same_cell`, 10 cases), and the row of facts outside a calendar that the plan does not list (`facts_outside_the_calendar_answer_as_the_general_evaluator`, 2 cases).
- **Order.** `TOPN` without `ORDER BY` gives its rows in the source's order by the plan, sorted by the evaluator: DAX promises none, but some tests of the evaluator read it.
- **Scans.** With the switch on, 29 of the reviewed questions of `crates/engine/tests/work_counts` cost the store over a tenth more (`SUMMARIZECOLUMNS` by month: two scans for one). Whether that is what the six slower lines of the pages pay was not looked for.
- **To do.** Answer each, or say its error in the plan where the evaluator only says one. The first come from `BICRAFT_BATCH=1 BICRAFT_OLD_CALLERS=FILE` on a suite.
- **Where.** `refuse(…)` in `crates/engine/src/preview_eval_batch*.rs`.
- **Priority.** P2: off by default, no user sees it; in the way of the evaluator's leaving. M (estimated).
- **Closed 2026-12-28, branch `claude/engine-reunion`.** No question is handed back any more ([Nothing stays](batch-evaluation.md#what-stays-with-the-evaluator)). Each of the above is answered, or is its error in the evaluator's words where the expression is read; `preview_eval_batch_answered_tests.rs` asks 167 such questions on three models, and every comparison drawn at random fails on a question that is not answered.
- **The differences above, one by one:**
  - *texts of which one is empty* (604 and 564): the columns of that test held two spellings of one text, which no load gives; as a load makes them (`as_loaded`) both answer alike;
  - *NaN*: a comparison with it holds nothing apart, as in the evaluator (`holds_nan`); undocumented, asked in [G942](#g942-what-only-power-bi-desktop-can-say-of-the-answers-of-the-engine-2026-12-28-closed-2026-12-31);
  - *the blank row*: the plan was wrong, where the table's key is a blank in one row (`rows_of_a_table_with_a_blank_key_are_its_own`, seen failing);
  - *an amount too large not told*: the plan was wrong, and gave a blank for the sum of a product of `CURRENCY(…)` whatever its size (a function's leaf was read once for all the rows; `told_once`, a query kept in `faults_found_stay_corrected`, seen failing);
  - *facts outside a calendar*: the plan was wrong: `LASTDATE`, a measure or `CALCULATE` in a condition on a column did not see the row's value alone (`enters_the_row`; three queries kept, seen failing).
- **Order.** An answer of 4,096 rows at most comes in the evaluator's order where nothing asks for one.

### G938. Three wrong answers of the plan by blocks (2026-12-28, closed 2026-12-28)

- **What.** With `BICRAFT_BATCH=1`, off by default (no user sees it), three questions drawn at random are not answered as the general evaluator answers them. Each is asked again alone by its seed, 2,400 cases.
  1. **An average keeps four decimals.** `SUMMARIZECOLUMNS(Sales[Qty], "a", VAR limit = [Units] RETURN AVERAGEX(VALUES(Cal[Year]), IF(CALCULATE(COUNTROWS(Sales)) > 4, DIVIDE([Mean], CALCULATE(COUNTROWS(Sales))), COALESCE(CALCULATE(SUM(Sales[Amount])), 3))))` is 49.1127 by the plan and
     49.11273333333333 by the evaluator: the average of amounts and decimal numbers together seems to be taken for an amount. `BICRAFT_FUZZ_SEED=676082`, `folds_answer_as_the_general_evaluator` (model 676082063, query 15).
  2. **A table variable as a filter inside an iterator.** `ROW("v", VAR t = VALUES(Prod[Cat]) RETURN SUMX(SUMMARIZECOLUMNS(Prod[Cat], t, "@x", DISTINCTCOUNT(Sales[Tag])), [@x]))` is 23 by the plan and 13 by the evaluator, under a role.
     `BICRAFT_FUZZ_SEED=524581`, `what_was_refused_held_to_roles_answers_as_the_general_evaluator` (model 524581049, query 15).
  3. **Rows a filter should have emptied.** A `COUNTROWS(Stock)` under a `FILTER(ALL(Sales), VAR q = MAX(Sales[Qty]) … Sales[Qty] <= q)` and a `USERELATIONSHIP` is 5 in two months where the evaluator is blank, so two rows more are shown.
     `BICRAFT_FUZZ_SEED=524581`, `any_question_the_plan_takes_is_answered_as_the_general_evaluator_does` (model 524581060, query 3).
- **Found** on 2026-12-28 by twelve new seeds for [G927](../gaps-open.md#g927-an-imported-column-made-ready-when-a-question-reads-it-what-is-left-2026-12-27), whose branch did not make them: the same seeds give the same answers on its base (e8152266), and with every column ready. Not corrected there.
- **Which is right.** The evaluator, by the comparison's rule; Desktop was not asked.
- **Left.** The cause of each (what is said above of the first is read from the figures, not from the code), then its correction, the query kept in `faults_found_stay_corrected`. M (estimated).
- **Priority.** P2: before the plan is switched on.
- **Closed 2026-12-28, branch `claude/engine-reunion`.** The three queries are in `faults_found_stay_corrected`.
  1. Right since the branches were joined (what an iterator gives keeps the type of its values).
  2. The plan was wrong: a table of a variable is a filter of its own in each cell (`Same`, `same_filters`); seen failing.
  3. The plan was wrong: a filter that kept no row went on filtering by the number of the row after the row of an iterator had replaced it (`without`); seen failing.

### G944. An average over texts under a filter on two columns is not the evaluator's in the plan by blocks (2026-12-28, closed 2026-12-28)

- **What.** With `BICRAFT_BATCH=1`, off by default (no user saw it): for each `Cat[Key]`, `CALCULATE(AVERAGEX(VALUES(Sales[Tag]), [Units]), FILTER(ALL(Sales[Qty], Sales[Tag]), Sales[Qty] <= 2.0 || Sales[Tag] = "01"), USERELATIONSHIP(Sales[Ship], Cal[Date]))` was 3.714 and 6.833 for two members by the plan, 2.75 and 6 by the
  general evaluator. Found by a new seed for [G925](../gaps-open.md#g925-functions-that-the-plan-by-blocks-asks-one-call-after-the-other-2026-12-27) (`BICRAFT_FUZZ_SEED=679244`, model 679244066, query 6).
- **The smallest question.** Neither the average, the "or" nor the relationship matters: `CALCULATE(SUMX(VALUES(Sales[Tag]), CALCULATE(COUNTROWS(Sales))), TREATAS({(1, "01"), (2, "x")}, Sales[Qty], Sales[Tag]))` was 1 for a member that has no row of either pair, and blank by the evaluator. A visual of these cells was as wrong.
- **Which is right.** The evaluator. [`VALUES`](https://learn.microsoft.com/dax/values-function-dax) gives the values left in the filter context, and [`CALCULATE`](https://learn.microsoft.com/dax/calculate-function-dax) replaces the filters on a column it sets: a text that no row of the cell has is not among those iterated, though
  its own value, taking the text's column away from the pairs, would find rows. The plan said so itself when asked otherwise: `COUNTROWS(VALUES(Sales[Tag]))` and `CONCATENATEX` over the same texts had 4 of them where the sum went through 7.
- **The cause.** `Run::met` (`preview_eval_batch_met.rs`) lists the pairs of a cell and a member, some without a row, where what is computed is blank for these. It is not when a filter of all the cells is on the member's column and on others: its value as a filter leaves the filter on the others alone, which shows more rows.
- **Done (2026-12-28, branch `claude/last-before-switch`).** Such members are read from the rows, for every iterator, every condition of a `FILTER`, and rows of a table as a filter with the relationships they followed. Kept in `faults_found_stay_corrected`, and in `a_member_out_of_a_filter_on_several_columns_is_not_among_the_values`,
  both seen failing without it. A new family of questions, filters on two and three columns together (`preview_eval_batch_columns_tests.rs`), found it 4 times in its first 3,600 questions, and none since.

### G930. A rank of each row of a table of a million rows goes past the time limit (2026-12-27, closed 2026-12-28)

- **What.** In the engine users have, `DEFINE VAR p = SELECTCOLUMNS(Fact, "g", Fact[Group], "x", Fact[Amount], "y", Fact[Id]) VAR r = ADDCOLUMNS(p, "k", RANK(SKIP, p, ORDERBY([x], DESC), PARTITIONBY([g]))) EVALUATE ROW("n", COUNTROWS(FILTER(r, [k] <= 3)))` over a drawn table of 1 M rows whose amounts have 11,651 different
  values ran on one thread for over 13 minutes, asked with `timeout_ms` 5,000, until its process was ended. On two other drawn tables of 1 M rows it takes 1.7 to 2.1 s.
- **Why it matters.** The question is neither answered nor stopped, by its limit at least; whether the caller leaving stops it was not tried.
- **Not looked into.** Which loop does not look at the clock: `crates/engine/src/preview_eval_window.rs` counts its work (`tick`) in the places read here. The plan by blocks answers the same question in some 0.1 s.
- **Found** by the bench of [G925](../gaps-open.md#g925-functions-that-the-plan-by-blocks-asks-one-call-after-the-other-2026-12-27) (`oracles/open-bench/places_questions.py`, question A12, model `events` of seed 344299). Not corrected there.
- **Priority.** P2: a large table variable, ranked row by row. S (estimated).
- **Closed (2026-12-28, branch `claude/order-first`).** The loop was in `ranks_of_rows` (`preview_eval_arranged.rs`): for each row it read again all the rows equal to it on the columns asked for, and looked at neither the clock nor the memory cap. In this table 950,000 of the million amounts are blank, which made 1.9 × 10^11 rows read. The rank of the rows
  of one group of an index is now told once and kept, the loop looks at the clock each 16,384 rows read, and the ranks held are counted against the memory cap; the rank asked of one row reads the clock too (`preview_eval_window.rs`). The same question on the same drawn table takes 0.5 s, in the engine users have.
- **Tests**, each seen failing on code broken on purpose: `rows_equal_to_one_another_are_read_once_for_the_rank_of_all` (the ranks not kept), `the_ranks_of_many_rows_stop_at_the_limit` (nothing charged, no look at the clock).

### G957. Measures that read the one before twice, nested, take two seconds by blocks (2026-12-28, closed 2026-12-29)

- **What.** With the plan switched on (`BICRAFT_BATCH=1`), `M1 = IF([M0] > 1, [M0] - 1, [M0] + 1)`, `M2 = IF([M1] > 2, [M1] - 2, [M0] + 2)` and so on, over three rows, asked by group: 2.1 s for 250 levels, 1.9 for 500, 2.1 for 1,000; the engine as it is, 26 to 48 ms. The answers are right. Chains without an `IF` take at most 174 ms at 1,000 levels.
- **Why it matters.** `measures_in_one_context_nest_a_thousand_deep` passes alone with the switch on, in 25.6 s instead of 1.2, and fails on a busy machine, its visual being told to take longer than a preview may. A person's measures nest five or ten deep: 2^10 readings are not felt.
- **Done (2026-12-28, branch `claude/plan-loose-ends`).** No count was behind it: 20 levels took as long as 500. Before an expression was computed by blocks, what it reads of the texts of each of its leaves was looked for by a walk of the whole expression, one for each leaf, and
  eight levels that read others twice are some thousand leaves. One walk tells all (`characters_read`). By group, 4 virtual cores, the plan before → after (the engine as it is): 20 levels 1,065 → 29 ms (3.3), 250 levels 1,045 → 44 (4.2), 500 levels 1,070 → 48 (7.2).
- **Priority.** P3.
- **Closed 2026-12-29, branch `claude/decimals-and-counts`.** What was asked once in the same filters is not asked again:
  - From the fifth measure down, one that reads others and was written out eight times already is translated once, whoever reads it (`NESTED_AGAIN`, `OFTEN`); before, the first eight levels were written out wherever they were read, some thousand expressions.
  - Under a calculation item, where a measure or an item reads what `ALLSELECTED` goes back to, reads another measure or asks `ISINSCOPE`, nothing was kept and each level doubled the time ([G868](../gaps-open.md#g868-a-general-way-of-evaluating-by-blocks-2026-12-26)). The values are kept by these too: the filters around the iterator and its
    rows, the columns of the grouping (`Run::backs_of`, `Engine::known_by`), and what an item reads through measures is followed (`Engine::items_told`), for the evaluator as well. Rows of nested iterators that depend on the same are asked once (`Run::rows_that_differ`), and no longer 64 at most.
  - By group over 200,000 rows, 4 virtual cores, before → after (the engine as it is): `IF` chains of 10 levels 21 → 2.1 ms (6.8), 20 levels 28 → 2.3 (4.6), 250 levels 32 → 6.9 (6.3); 15 levels through `CALCULATE` 16 → 5.9 (57), under an item that goes back to `ALLSELECTED` 280 → 4.1 (9.4), under one that reads a measure 277 → 3.0 (7.6). On one thread the same.
  - Test: `measures_that_read_twice_under_an_item_are_evaluated_once`; on the code before, 768 evaluations for 8 levels and 49,152 for 14, then a question over its 30 seconds.

### G1008. A short list from a file just opened, by the plan by blocks (2026-12-28, closed 2026-12-29)

- **What.** The first question on a large `.pbix` that lists a few rows (`TOPN(20, SELECTCOLUMNS(T, …), …)`) reads these rows alone from the file
  ([G852](../gaps-open.md#g852-a-file-opened-cold-what-is-left-2026-12-26)); with `BICRAFT_BATCH=1` the plan finds the same rows, then reads each column shown whole. The answers are the same.
- **Seen.** `a_list_reads_what_it_shows_in_its_rows_alone` fails with the switch on ("id was read whole"), on `lead-merge-1225c` as on the branches made of it: the two lots that met there were each tested without the other. The suite passes with the switch off.
- **Closed.** `claude/switch-on` had found and corrected it at the same time; the test passes on the tree that joins the two (branch `claude/reunion-017-b`).
- **Was left.** Have the plan's lists (`Run::held`, `preview_eval_batch_pages.rs`) ask for the columns of few rows as `Engine::few_of_rows` (`preview_eval_shownrows.rs`) does. S (estimated).
- **Priority.** P2: only the first question on a file, and only once the plan is on.

### G1002. A sum of decimal numbers takes two to three times longer for each row past 32 rows a value (2026-12-28, closed 2026-12-29)

- **What.** A column of doubles of many values is read as one number a row where it has more than a value for 32 rows, else through a table by code (`RealValues::by_row`, [Sums of doubles](storage-engine.md#sums-of-doubles-cratesscansrcexactrs-realsrs-2026-12-24-g772)).
  The rule says how large the numbers by row are beside the table, not whether the table fits in a core's cache. A column of 0.9 M values has its numbers by row at 10 M rows and not at 100 M: there each row looks into 7 MB, and a total takes 35 times as long for ten times the rows (2.5 → 87 ms).
  The plan by blocks and the engine as it is both read it so.
- **Measured (2026-12-28, branch `claude/hundred-million`)**, 100 M rows, 4 threads, two unlike models (0.9 and 1.7 M values), numbers by row from 262,144 values on: ×1.3 to ×2.5 faster on 18 of 24 questions, slower on two (a median and a card, ×0.8 and ×0.9). It costs 8 bytes a row, 750 MB for a
  column, given back first when room is needed, and 0.4 s more for the first question that adds the column up.
- **To try.** The numbers by row from the second question on, so that the first is as fast as now; four bytes a row where every value is a whole number of hundredths (the double nearest to it, checked once), half the memory. Both S (estimated).
- **Where.** `crates/scan/src/reals.rs`, `Engine::real_values` (`crates/engine/src/preview_eval_storage.rs`).
- **Priority.** P2: at 10 M rows and below only columns of 65,536 to 312,500 values are concerned.
- **Closed 2026-12-29, branch `claude/decimals-and-counts`.** Both ways were taken ([how](storage-engine.md#sums-of-doubles-cratesscansrcexactrs-realsrs-2026-12-24-g772)). The first question reads the table by code as before; from the second on a column whose values are whole numbers of tenths, hundredths … millionths has
  them by row in four bytes; from the fourth, any other in eight. They are made only where memory has room and are the first thing of a column let go of.
  - **Measured**, two columns of our own (hundredths, and sevenths, which no decimal number is), before → after. Ten questions, 4 threads: 10 M rows of 0.28 M values 128 → 101 ms, 40 M of 0.9 M values 553 → 360, 100 M of 1.7 M values 1,384 → 903 (the first runs in it, that make the rows); one thread 397 → 274, 2,082 → 1,082, 5,939 → 2,833. A total of hundredths
    at 100 M rows: 124 → 43 ms, 605 → 123 on one thread.
  - **What it costs**, 100 M rows, 4 threads, a new process, by region: first question 414 → 412 ms; the second 165 → 233, then 101 to 102 for 165 to 170. In eight bytes the fourth takes 458 for 172, then 92. Four bytes a row are 381 MB a column at that size, eight 763.
  - Tests: `numbers_by_row_are_made_for_the_question_that_comes_back_and_let_go_of_first` (seen failing when they were made one question late), `a_number_in_parts_is_the_same_number`, and the kernels' own tests with the new form.
  - Left: [G1054](../gaps-open.md#g1054-decimal-numbers-by-row-take-eight-bytes-where-four-would-do-2026-12-29).

### G963. Counting the members that a filtered grouping keeps is slower by the plan by blocks (2026-12-28, closed 2026-12-28)

- **What.** `EVALUATE ROW("n", COUNTROWS(CALCULATETABLE(SUMMARIZECOLUMNS(Sales[Customer], "a", [Amount]), Calendar[Year] = 2024)))`, a column of 100,000 customers over 1 million rows, caches emptied, 4 virtual
  cores: 5.9 ms with the engine as it is, 11.5 with the plan (off by default), through the browser app; on one thread 2.7 and 12.9 ms. The answers are the same. At 100,000 rows, 3.5 and 4.8 ms.
- **Closed 2026-12-28, branch `claude/plan-loose-ends`.** The guess was right: a cell was made for each customer, then its amount, only to be counted. Where the rows of the facts alone keep a cell (each value an aggregation of one table, one of them of a column without a blank), the values of
  the grouping's column that these rows have are counted instead (`counted_cells`). A question of the same shape on synthetic data (1 million rows, 100,000 customers, 4 virtual cores): 1.0 to 1.3 ms by the plan, 0.8 to 1.4 by the engine as it is; it was not timed on one thread nor through the browser.

### G771. A filter on pairs across a many-to-many relationship keeps a pair it does not hold (2026-12-24, closed 2026-12-28)

- **Gap.** `SUMMARIZECOLUMNS(Answers[Channel], Panel[Label], F, "n", COUNTROWS(Answers))`, where `F` holds pairs of the two columns
  and a respondent may be in several panels through a bridge, shows the pair (web 1, panel 1) that `F` does not
  hold, when `F` has (web 1, panel 0) and some respondents are in both panels. The group's filter and the pairs' filter are each
  met by some member of the row, not by the same one. Seen on `survey 16` of seed 319122, with the general evaluator's rules in `CALCULATE` too.
- **Seen in a visual too** (`claude/slowest-tenth-again`): filtered by a measure over a month and a seller reached through a many-to-many relationship, `zones 17` of
  seed 328104 at 1 M rows shows 108 rows where the filter keeps 107 pairs; the odd one has 7,464 rows of the facts.
- **Seen again (2026-12-25)**: `survey 21` of seed 866712 at 10 M rows, pairs of a wave and a panel kept by a count of rows, shows 264 rows where DuckDB,
  Polars and DataFusion keep 127. It is no longer one row too many.
- **Cause.** `Engine::filters_of` (`preview_eval_together.rs`) keeps the values together on the tables that lead to several of them. The facts do
  not lead to the many side of such a relationship, so each table is filtered by its own part alone. `Engine::combos_together`, which would
  drop the pair from the grouping, reads the same filter and finds none.
- **Left.** Which rows Power BI gives needs its engine: a filter on the columns of tables that only a many-to-many relationship joins, in
  `CALCULATE` and in `SUMMARIZECOLUMNS`. A relational join would leave the pair out. Then one rule for the evaluator and
  the fast paths.
- **Asked of Power BI Desktop 2.161.851.0 (2026-12-28, [the session](../dev/desktop-session.md#done-on-2026-12-28)).** Only the pairs of the filter: `phone/P1` 2 and `web/P0` 2, where BIcraft gives four rows with `phone/P0` 1 and `web/P1` 1. In `CALCULATE` the rows left are 4 in both. The same question on `panel.bim` gives the same two pairs. **To correct**: `SUMMARIZECOLUMNS` leaves out the pairs the filter does not hold.
- **Where.** `Engine::mask_from`, `Engine::propagate_codes` (`preview_eval.rs`), `preview_eval_fan.rs`.
- **Effort.** S with the engine, then M. **Priority.** P1: a row too many, without a word, if Power BI leaves it out.
- **Closed 2026-12-28, branch `claude/desktop-filters`.** `SUMMARIZECOLUMNS` gives no group that the filter does not hold, by the plan by blocks and by both evaluators: where no table leads to all the columns of the pairs, the pairs are kept whole beside the part of each table (`filters_of` in `preview_eval_together.rs`), and `combos_together` leaves the other groups out. `pairs-by-a-bridge` of `tests/documented/desktop.json`, on two models, seen failing. What Desktop counts where the groups are not the pairs themselves was not asked: [G986](#g986-filters-windows-and-roles-the-next-questions-for-desktop-2026-12-28-closed-2026-12-31).

### G901. A sum over the values of a column whose rows a role hides, all, counts one that is not listed (2026-12-26, closed 2026-12-28)

- **What.** `EVALUATE ADDCOLUMNS(VALUES(Cat[Name]), "a", CALCULATE(SUMX(VALUES(Prod[Cat]), CALCULATE([Units]))), "p", CALCULATE(COUNTROWS(VALUES(Prod[Cat]))))`, read by a user whose role hides every product: on the row of the blank category `[p]` is blank, no value is listed, and `[a]` is the
  sum of the sale whose product is not seen. The general evaluator gives a blank, which agrees with `[p]`; the engine as it is and the plan by blocks ([G868](../gaps-open.md#g868-a-general-way-of-evaluating-by-blocks-2026-12-26)) both give the sum. Found by its random comparisons:
  `several(&mut Rng(7_597_894_098), true)` of `preview_eval_same_tests.rs`. No row that the role hides is told: the sale is one that `COUNTROWS(Sales)` shows too.
- **Wider than its title** (seen 2026-12-27, random comparisons, seed 821737 of `the_first_rows_of_a_matrix_are_the_general_evaluators`, query 7, a reader held to roles). A role on the facts that filters their dimension too (security in both directions) may hide *some*
  products while facts of theirs stay visible: `ROW("v", SUMX(VALUES(Prod[Id]), CALCULATE(SUM(Sales[Amount]))))` is 39,733 by the engine as it is and 22,669 by the general evaluator, though `VALUES(Prod[Id])` lists one product, of 22,669, in both; an average of the members, by month or by a category, is wrong in the same way.
- **Done (2026-12-27, branch `claude/one-engine-callers`).** The plan by blocks was right already: it asks whether the facts of a member that a role hides show a blank one before it folds (`under_a_hidden_blank`). The question stands now in `members_seen` (`crates/engine/src/preview_eval_percell.rs`), which every fold over members goes through, the plan's and
  the others'; such a fold goes to the general way. Test: `a_fold_over_members_counts_none_that_a_role_hides`, sums, averages, extremes and counts over the values of seven columns, alone, by a category and by month, on the model the fault was found on and forty drawn ones held to roles: 19 answers of the engine as it is were wrong without the correction, none of the plan's; none is now.
- **Smallest case** (2026-12-28, while the [Desktop session](../dev/desktop-session.md) was made). `P` of three products, `S` with one sale of product 1, `I` one to one with `P` with a row for product 2 alone; `S` to `P` filters both ways, security too; a role that filters `S` and keeps the sale.
  `ROW("listed", COUNTROWS(VALUES(P[Cat])), "sum", SUMX(VALUES(P[Cat]), CALCULATE(SUM(S[Q]))))` gives a blank and 5. With a row of `I` for product 1, or without `I`, one category is listed and the sum is 5. So the question is also whether the product should be hidden at all: nothing filters `I` but the sale, through the product.
- **Asked of Power BI Desktop 2.161.851.0 (2026-12-28, [the session](../dev/desktop-session.md#done-on-2026-12-28)).** On the smallest case, under the role: one category is listed and the sum is **4**; BIcraft gives a blank for both. The product with a sale the role leaves is seen, and so is its category: **the hiding is wrong**, not the sum alone.
- **Where.** `members_told` in `crates/engine/src/preview_eval_percell_fold.rs`, `added_up` in `preview_eval_batch_fold.rs`, and the shapes that fold members: not established which.
- **Priority.** P1 since 2026-12-27: roles that hide some members are usual where security goes both ways, and nothing says the figure is wrong.
- **Closed 2026-12-28, branch `claude/desktop-filters`.** The role's filter went from the sales to the product, from it to its empty one-to-one partner, and back, where it took the product away. It no longer goes back across the relationship it came by (`propagate` in `preview_eval_rls.rs`): one category is listed and the sum is 4, by every way. `role-categories` and `role-sum` of `tests/documented/desktop.json`. No hidden row is told: the reader sees the sale, and the product's key in it.

### G872. The blank member of a category under a role, in an iterator: two answers (2026-12-26, closed 2026-12-28)

Found by the random comparisons of G285 with a new seed; the tree before branch `claude/wrong-answers-measures` differs in the same way.

- **What.** `SUMMARIZECOLUMNS(Sales[Ship], Cat[Name], FILTER(ALL(Sales[Qty]), Sales[Qty] >= 0), "v0", MAXX(VALUES(Prod[Name]), CALCULATE(MAX(Sales[Qty]))))`, under a role that
  filters the sales and through them the products (security filters both ways). One sale of 4, of a product whose category is not in `Cat`: the fast path shows the row (blank category, 4), the general evaluator no row.
  `BICRAFT_FUZZ_SEED=866202778` with `BICRAFT_FUZZ_CASES=12`, query 1 of `every_fast_path_answers_as_the_general_evaluator`; `a_saved_and_reopened_model_answers_as_before` and
  `queries_that_follow_others_answer_as_each_alone` find it too. Whether the role is needed was not tried apart.
  Smaller (2026-12-27, seed 648574020 of `several`, held): `ROW("b", MAXX(VALUES(Prod[Name]), CALCULATE(COUNTROWS(Sales))))` is 1 by the fast path and nothing by the general evaluator, where `VALUES(Prod[Name])` lists no member. The plan by blocks answers as the general evaluator.
- **Which is right.** Read, not seen on the engine: the blank member of `Cat` holds that product, so 4 is expected and the general evaluator is the one that is wrong.
- **To do.** Follow the filter of the blank member from `Cat` to `Prod` in the general evaluator (`Engine::mask_from`, `hidden_blank`), then compare.
- **Asked of Power BI Desktop 2.161.851.0 (2026-12-28, [the session](../dev/desktop-session.md#done-on-2026-12-28)).** Under the role, the blank category has a value (4) and one row is listed; BIcraft gives blanks. The fast path was right, **the general evaluator is to be corrected**, as the entry expected.
- **Effort.** S to M. **Priority.** P2.
- **Closed 2026-12-28, branch `claude/desktop-filters`.** The same cause as [G901](#g901-a-sum-over-the-values-of-a-column-whose-rows-a-role-hides-all-counts-one-that-is-not-listed-2026-12-26-closed-2026-12-28): the product of the sale was hidden by its empty one-to-one partner. The blank category has 4 and one row is listed, by every way (`role-by-category`, `role-rows` of `tests/documented/desktop.json`).

### G893. The rows of a table related one to one, turned into filters: the storage engine and the general evaluator disagree (2026-12-26, closed 2026-12-28)

- **What.** `EVALUATE ROW("a", SUMX(Info, CALCULATE(COUNTROWS(VALUES(Cat[Name])))))`, where `Info` is related one to one with `Prod` and `Prod` many to one with `Cat`. The engine as it is (0.15.1, nothing switched on) counts one member more than the
  general evaluator that the tests take for the reference: 5 and 4, 9 and 8, on 96 of 400 random models of `preview_eval_same_tests.rs` (`plain(&mut Rng(32_000 + m))`, the first at `m` = 4). `CALCULATE(COUNTROWS(Sales))` and
  `CALCULATE(COUNTROWS(VALUES(Prod[Name])))` agree on all of them. The models that differ look like those with a row that leads to no category, whose blank row one of the two shows and the other does not: not established.
- **Also (2026-12-26, [G868](../gaps-open.md#g868-a-general-way-of-evaluating-by-blocks-2026-12-26)).** `EVALUATE ADDCOLUMNS(VALUES(Info[Grade]), "a", CALCULATE(MINX(VALUES(Prod[Id]), CALCULATE(SUM(Info[Grade])))))` on `several(&mut Rng(8_057_637_016), false)`: for the grade
  whose one row has no product, the engine as it is and the plan by blocks give 2, the general evaluator a blank. The evaluator gives 2 for the same `MINX` where the date filters it, not the grade.
- **So one of the two is wrong**, and which one is not known. Found by the random comparisons of [G868](../gaps-open.md#g868-a-general-way-of-evaluating-by-blocks-2026-12-26); the plan by blocks refuses the case. Not corrected here.
- **Left.** The query beside Desktop on a synthetic model with an `Info` row that has no product and a product that has no category; then the wrong one corrected, with the query kept as a test. S to M (estimated).
- **Asked of Power BI Desktop 2.161.851.0 (2026-12-28, [the session](../dev/desktop-session.md#done-on-2026-12-28)).** The least product of grade C, which has no product, is **blank**, where BIcraft gives 5 (A 1 and B 2 in both); the categories counted are 3 in both. So **the general evaluator is right**, and the storage engine is to be corrected.
- **Where.** `one_row_filters` in `crates/engine/src/preview_eval_onerow.rs`, `transition_one` in `preview_eval.rs`.
- **Priority.** P1: two ways of the same engine give two answers and nothing says so.
- **Closed 2026-12-28, branch `claude/desktop-filters`.** Desktop's two answers are one rule: a *row* without a partner that becomes filters leads to the blank row of the other table and to those further on, as any row without a match (3 categories: the general evaluator and the plan were wrong); a filter on a *column* of the row's table does not (grade C has no product: the engine as it is was wrong, which listed the blank product among the members it folded). `rows_filters` in `preview_eval.rs`, `alone_across_a_pair` in `preview_eval_percell.rs`; the plan no longer sets such rows apart. `rows-one-to-one` and `least-product-of-a-grade` of `tests/documented/desktop.json`, and `a_row_without_a_partner_leads_to_the_blank_rows_further_on` on 40 drawn models, seen failing.

### G778. What Desktop shows of a partner's blank member under a measure filter (2026-12-24, closed 2026-12-28)

- **What.** A table of columns alone, `Info[Grade]`, filtered by `[Units] > 2`, where `Info` is joined one-to-one to `Prod` and some products sold
  have no row in it. BIcraft lists their blank grade since 2026-12-24, as a table that shows the measure does, and as
  `FILTER(SUMMARIZECOLUMNS(Info[Grade], …, "u", [Units]), [u] > 2)` gives. Before, 0.14.0 included, the row was left out, but by
  the row-by-row evaluator; a filter on `Prod` hid it.
- **Only Desktop can settle.** Whether its visual shows that row.
- **Where.** `Query::conditions` (`crates/engine/src/preview.rs`), `evaluate` (`preview_eval.rs`); the test
  `a_measure_filter_alone_keeps_the_blank_member_of_a_partner`.
- **Asked of Power BI Desktop 2.161.851.0 (2026-12-28, [the session](../dev/desktop-session.md#done-on-2026-12-28)).** The page's table of columns alone lists **grade A only**: no blank grade. The query with the measure gives the three rows of BIcraft (blank 19, A 7, B 2). **To correct**: the visual of columns alone leaves the blank member out.
- **Effort.** S. **Priority.** P3.
- **Closed 2026-12-28, branch `claude/desktop-filters`.** A visual of columns alone lists what it lists without the filter; the filter's measure then says which of these rows stay ([the rule](../formats/dax-functions.md#filters-windows-and-roles-as-desktop-answers-2026-12-28)). `a_measure_filter_alone_lists_no_blank_member_of_a_partner`, turned to Desktop's answer. Over a DirectQuery source grouped there too since 2026-12-29 ([G1079](#g1079-found-beside-the-lines-slower-than-in-0152-2026-12-29-closed-2026-12-29)).

### G355. A measure filter that a blank passes (2026-12-23, closed 2026-12-28)

Found by [G285](../gaps-open.md#g285-every-fast-path-gives-the-general-evaluators-answer-2026-12-23).

- **Gap.** What Desktop shows under a measure filter that a blank passes (`[Units] <= 4`, a blank counting as 0) is
  **not observed**. The two evaluators gave two answers: a table of `Cat[Rank]`, `Cat[Key]` and `Sales[Ship]` had
  206 rows by one, those whose `[Units]` is blank among them, and 42 by the other.
- **Done (2026-12-24, branch `claude/wrong-answers-left`).** Both follow the reading the public reference supports: `SUMMARIZECOLUMNS` leaves out
  the rows whose expressions are all blank
  ([SUMMARIZECOLUMNS](https://learn.microsoft.com/dax/summarizecolumns-function-dax)), and the only
  expressions of a visual of columns alone are the measures that filter it. Such a visual leaves out the rows where they are
  all blank (`drop_rows_without_values`, `crates/engine/src/preview.rs`): 42 rows. "Show items with no data" keeps
  them, and a measure that is 0 there (`[Units] + 0`) is a value, which the row-by-row evaluator missed. The random
  comparison of the evaluators takes these filters now.
- **Consequence to know.** A filter "is blank" on a measure over a visual of columns alone shows nothing, unless "Show
  items with no data" is on.
- **To observe in Desktop.** A table of columns alone, then with a measure, under `is less than or equal to` and
  `is blank` on a measure blank for some rows, with and without "Show items with no data". Also: a visual with
  a value, where a row shows when the value is not blank whatever the filter's measure is, and does not when only the
  filter's measure has one; and a table of columns alone whose conditional formatting reads a measure, where the
  row-by-row evaluator, which answers when the first cannot, leaves out the rows where that measure is blank.
- **Asked of Power BI Desktop 2.161.851.0 (2026-12-28, [the session](../dev/desktop-session.md#done-on-2026-12-28)).** Months where a measure is at most 4, columns alone: **8 months**, the 6 without a value among them, where BIcraft lists 2; with the measure shown, 2 in both. Where the measure is blank: **6 months**, none here. A blank counts as 0 and passes. **To correct**, columns alone.
- **Effort.** S once observed.
- **Closed 2026-12-28, branch `claude/desktop-filters`.** A visual of columns alone keeps the rows without a value where the condition holds for a blank, `is blank` too; it goes to the evaluator that lists the rows, not to the one that reads them from the values. `a_measure_filter_alone_that_a_blank_passes_keeps_rows_without_a_value` and, over DirectQuery, `a_filter_a_blank_passes_keeps_what_the_source_groups_nothing_of`, both turned to Desktop's answer. Columns of several tables, and a format that reads a measure, were not asked: [G986](#g986-filters-windows-and-roles-the-next-questions-for-desktop-2026-12-28-closed-2026-12-31).

### G967. `ROWNUMBER` and `RANK` over a table written in the query are blank (2026-12-28, closed 2026-12-28)

- **What.** `EVALUATE VAR t = {30, 10, 20} RETURN ADDCOLUMNS(t, "r", ROWNUMBER(t, ORDERBY([Value])))` gives a blank on every row; so do `GENERATESERIES`, `DATATABLE` and `SELECTCOLUMNS` of new names, and `RANK`. `RANKX` over the same table ranks it, and a table with one column of the model (`ADDCOLUMNS(VALUES(Prod[Id]), …)`) is numbered.
  `OFFSET` over it is refused in words, `INDEX` answers. No row is the current one, since the columns have no lineage to be known by; several rows that disagree are then a blank, as on a total row.
- **Which is right is not known.** The page of [ROWNUMBER](https://learn.microsoft.com/dax/rownumber-function-dax) does not say it. Found while the question of [G914](#g914-rank-over-amounts-that-a-double-does-not-tell-apart-2026-12-27-closed-2026-12-28) was written for the Desktop session; not corrected here.
- **Left.** Desktop's answer (question `G967` of [the session](../dev/desktop-session.md)); then the numbers, or a refusal in words as `OFFSET` has, rather than a blank that nothing explains. S (estimated).
- **Asked of Power BI Desktop 2.161.851.0 (2026-12-28, [the session](../dev/desktop-session.md#done-on-2026-12-28)).** **Refused**. **To correct**: refuse it in words, as `OFFSET` is.
- **Where.** `window_scalar` and `placed` in `crates/engine/src/preview_eval_window.rs`.
- **Priority.** P2.
- **Closed 2026-12-28, branch `claude/desktop-filters`.** Refused, in the words `OFFSET` has: every column of the relation was added by a table function (`no_current_row` in `preview_eval_window.rs`). `rownumber-of-a-written-table` of `tests/documented/desktop.json`, seen failing.

### G892. A blank that `ALLEXCEPT` leaves of a row, beside the rows without a match (2026-12-26, closed 2026-12-28)

- **What.** `SUMX(Product, CALCULATE(COUNT(Sales[Weight]), ALLEXCEPT(Product, Product[Name])))`, where a product has no name and some sales have no product. What is left of the row is a blank name. The evaluator keeps the products
  without a name, not the blank row that stands for the sales without a product (`row_mask` in `preview_eval_onerow.rs` leaves it out on purpose); a filter written `Product[Name] = BLANK()` keeps both. Whether a context transition does as the one or
  as the other in Analysis Services is not known here. Found by the random comparisons of [G868](../gaps-open.md#g868-a-general-way-of-evaluating-by-blocks-2026-12-26); the plan by blocks refuses the case.
- **Left.** The query beside Desktop, on a synthetic model; then the evaluator or the plan follows the answer. S (estimated).
- **Asked of Power BI Desktop 2.161.851.0 (2026-12-28, [the session](../dev/desktop-session.md#done-on-2026-12-28)).** **7**, where BIcraft gives 6: the sales without a product are counted, as with a written filter. **To correct**: the transition keeps the blank row.
- **Priority.** P3.
- **Closed 2026-12-28, branch `claude/desktop-filters`.** What is left of a row is the filter that would be written on the columns left: where they are blank, the blank row is kept too, and the blank row iterated keeps the rows blank there (`row_keeps_blank` in `preview_eval_onerow.rs`, `project` in `preview_eval.rs`). `allexcept-of-a-blank-name` of `tests/documented/desktop.json`: 7.

### G888. `GENERATE` of no row loses the columns of its second table (2026-12-26, closed 2026-12-28)

- **What.** Where the first table has no row, the evaluator learns the columns of the second by making it without a row (`preview_eval_tables.rs`, `GENERATE`). A second table that reads the row fails there, the failure is dropped, and
  the answer has the first table's columns alone. So its columns depend on the data: a query over it that names one of the others then fails. Smallest query, `T` a table with a column `g`:
  `EVALUATE GENERATE(FILTER(VALUES(T[g]), FALSE()), ROW("n", T[g]))` gives `T[g]`; with one row it gives `T[g]` and `[n]`. Found on 2026-12-26 by the comparisons of
  [G868](../gaps-open.md#g868-a-general-way-of-evaluating-by-blocks-2026-12-26), whose plan knows the columns before any row and gives them all; the evaluator is not corrected here.
- **Left.** Tell the columns from the expression (`static_cols`) where it cannot be made without a row; `GENERATEALL` too. What Power BI answers is to be seen by a black-box test: it is expected to give every column. S (estimated).
- **Asked of Power BI Desktop 2.161.851.0 (2026-12-28, [the session](../dev/desktop-session.md#done-on-2026-12-28)).** Every column is given: `Cat[Name]` and `[n]`. **To correct**, as foreseen.
- **Where.** `"GENERATE" | "GENERATEALL"` in `crates/engine/src/preview_eval_tables.rs`; the tests of the plan allow for it (`as_the_reference` in `preview_eval_batch_tests.rs`).
- **Priority.** P3: an empty table under a `GENERATE` is rare, and nothing is wrong but the columns.
- **Closed 2026-12-28, branch `claude/desktop-filters`.** The second table is made alone, then in a row of blanks, then told from how it is written, until one gives its columns (`cols_without_a_row` in `preview_eval_tables.rs`). `generate-of-no-row` of `tests/documented/desktop.json`; the random comparisons of the plan no longer allow for missing columns.

### G943. An average of amounts and whole numbers together is rounded or not by how it is read (2026-12-28, closed 2026-12-28)

- **What.** Beside a fixed decimal number, a whole number makes one more: the greater or the lesser of the two has the wider type (seen on Desktop 2.159, [dax-functions.md](../formats/dax-functions.md#currency-arithmetic)), so that `AVERAGEX(T, MAX(T[Amount], 0))` is an amount and has four decimals. `least_or_greatest` (`crates/engine/src/preview_eval.rs`) gives a decimal number for an amount beside a number of another type:
  the general evaluator gives 0.666666666666667 for 0.6667, and the engine users have, as the plan by blocks, one or the other by whether the values are read as arrays of amounts. The difference is past the fourth decimal of an average; sums are the same.
- **Why it is not a line.** A value does not tell a whole number from a decimal one that happens to be whole (`MAX(c, real)` is a decimal number): the types of the two arguments are to be given to the function, in each of its four callers.
- **Found** on 2026-12-28 while `CEILING`, `FLOOR` and `MROUND` of amounts, and an amount times a quotient of amounts, were made one answer (branch `claude/engine-reunion`): nine of 48 expressions over 4 models. The draws do not average such an expression.
- **Left.** As above. S to M (estimated).
- **Priority.** P2: a figure shown to two decimals does not change; one compared or summed by a program does.
- **Closed 2026-12-28, branch `claude/two-answers`.** The function is given the types of its two arguments (`amount_and_whole` in `crates/engine/src/preview_eval.rs`), by the plan by blocks, the general evaluator, the blocks and the visual calculations; the row-by-row evaluator follows the same
  rule (`currency::wider`). An amount beside a whole number, a yes/no value or a blank gives an amount; beside a decimal number, by its value or its type, a decimal number. So is one value alone (`MAX([Amt], 0) / 7` has four decimals). A result past what an amount holds is an error, as for `+`; the lesser of an amount and a very large whole number is no error.
- **Test.** `the_lesser_and_the_greater_of_an_amount_and_a_whole_number_are_amounts` (`preview_eval_two_answers_tests.rs`), seen failing; the drawn numbers of a row take `MIN` and `MAX` of two expressions, averaged among others.

### G894. A table that filters itself loses the rows without a match across a one-to-one relationship (2026-12-26, closed 2026-12-28)

- **What.** A **wrong answer**, in the general evaluator and with the storage engine alike. With `Info[Id]` and `Prod[Id]` in a one-to-one relationship, `CALCULATE(COUNTROWS(Info), Info)` counts 11 of the 14 rows of `Info` where
  three have no row in `Prod`, and `CALCULATE(SUM(Info[Grade]), FILTER(Info, TRUE()))` leaves out their grades. Every row of a table is in that table: it should be 14. Seen on 2026-12-26 by the comparisons of
  [G868](../gaps-open.md#g868-a-general-way-of-evaluating-by-blocks-2026-12-26) (`preview_eval_batch_coverage_tests.rs`, model 8940406041), whose plan by blocks counts 14; not corrected here.
  Seen again the same day: `CALCULATETABLE(SUMMARIZECOLUMNS(Cal[Month], "v0", AVERAGEX(CALCULATETABLE(VALUES(Prod[Id]), ALL(Cal)), AVERAGE(Info[Grade]))), Info, ALLEXCEPT(Sales, Cat[Name]))` (model 3141836035) averages 17 products, 22/17, where the plan
  has the grade of the row of `Info` without a product too, 25/18.
- **Why (read in the code).** `rows_filters` places a filter on each table the rows lead to, `Prod` here. Such a relationship filters both ways, so the filter on `Prod` comes back to `Info` and keeps the rows that match one of `Prod`;
  those that lead to its blank row match none.
- **Left.** The filters made of the rows of a table say nothing more to that table itself (the plan's rule, `Ctx::implied` in `preview_eval_batch_rows.rs`). The same is to be looked at for a two-way many-to-one relationship.
  What Power BI answers is to be checked beside a black-box test. S (estimated).
- **Where.** `rows_filters` in `crates/engine/src/preview_eval.rs`; `a_table_as_a_filter_keeps_its_rows_without_a_match` holds the plan's answer.
- **Priority.** P1: the answer is wrong and nothing says so.
- **Closed 2026-12-28, branch `claude/desktop-filters`.** The rows that lead to no partner now keep the blank row of the partner's table ([G893](#g893-the-rows-of-a-table-related-one-to-one-turned-into-filters-the-storage-engine-and-the-general-evaluator-disagree-2026-12-26-closed-2026-12-28)), and it keeps them in turn: 14 rows of 14, by every way. The random comparisons no longer leave these questions out.

### G985. A page read without a second click is kept without its values (2026-12-28, closed 2026-12-28)

- **What.** On Windows, a `.pbix` of 1,000,000 rows open in `bicraft-cli view`, its second page shown, nothing touched for 30 seconds, the program ended: the next opening is on the second page, but none of its values were kept, they are computed again. One more click some seconds later, and they are kept.
- **Why.** The state is written once, two seconds after the last action. An answer is kept only once the whole file was checked (`store_checked`, [G951](../gaps-open.md#g951-which-check-an-answer-waits-for-the-maintainers-choice-2026-12-28)), which starts when nobody asks any more: the page is written without the values, and nothing writes again.
- **In the app** the loop is the same (`apps/bicraft-desktop/src/local.rs`: closing writes only when the two seconds are not over). Read, not run.
- **Left.** Write again once the check has ended. S (estimated).
- **Where.** `Session::keep_last_state` and `Keys::of` in `crates/engine/src/preview_last.rs`; `keep` in `apps/bicraft-cli/src/view_cmd.rs` and `apps/bicraft-desktop/src/local.rs`.
- **Priority.** P3: the values are right, they come later than promised by [G936](../gaps-open.md#g936-a-report-opens-on-what-it-last-showed-what-is-left-2026-12-27).
- **Closed 2026-12-28, branch `claude/page-kept`.** The front ends still ask once. What is written at once is the page; the values known then follow when the check of the file ends well, by the thread that writes (`Written::keep`), and never when it does
  not. A window that closes does not wait for a quiet moment: the thread takes part in the check, for a second at the most. The newest write takes the place of one that waits, and *Remove* ends it.
- **Found on the way, and corrected with it:**
  - `bicraft-cli view` stopped by Ctrl+C kept nothing of its last two seconds: it now keeps it, then ends (exit code 130, a second at the most; a second Ctrl+C ends it at once).
  - after another program changed the file, neither the viewer nor the app kept the new values before the next click;
  - the report's theme, settings and own measures were not in the key of an answer kept: a table that a new theme gives a total row without an answer showed its old rows before its error;
  - a table scrolled past its first 1,000 rows, or a cell selected, while the values kept were shown lost its rows (read again) and its selection when the same values came from this session;
  - a screen reader heard that the data is being updated from the status bar alone, which the reading view does not have: each visual now says it in its description.
- **Tests**, each seen failing without its correction: `what_is_kept_before_the_check_ends_gets_its_values_after`, `a_window_closed_at_once_keeps_its_page_and_its_values`, `values_waiting_for_the_check_go_with_what_is_removed_or_with_the_file`,
  `a_theme_that_changes_the_answer_of_a_table_is_another_question` (`preview_last_tests.rs`); `a_table_scrolled_stays_where_it_is_when_the_same_values_come`, `a_visual_of_an_earlier_session_says_so_to_who_reaches_it` (`bicraft-ui`);
  `a_viewer_stopped_at_once_keeps_what_it_showed` (`bicraft-cli`).

### G820. A product whose total is past a Currency (2026-12-25, closed 2026-12-28)

- **What.** `SUMX(T, T[whole] * T[currency])` is refused with "the result of a Currency operation is too large or too small" once its total passes
  922,337,203,685,477.5807, where SQL engines, whose decimals are wider, give a number. `meters 07` of seed 609665 and `ledger 09` of seed 129246 of `engine-bench
  unseen`, 10 M rows: the largest row of the first is 989,712,449,632.57, which fits; its smallest month is 1.3 × 10^17, 140 times the largest Currency.
- **Not a fault.** It was reported as a product of two Currency columns. It is one of a whole number and a Currency, which DAX types as a Currency
  ([dax-functions.md](../formats/dax-functions.md#currency-arithmetic)): there is no right number of that type. Two Currency columns multiplied are a
  decimal number on every way a cell is computed, past that limit too.
- **Checked.** `a_product_has_the_limit_of_its_type`: eleven sums, averages and products, by the general evaluator, the storage engine, a visual and the row-by-row evaluator.
  `every_way_gives_the_same_error_for_the_same_cell` also draws `PRODUCTX` and casts before the operation: 2,400 cases on each of six seeds, none differs.
- **Left.** (1) What Power BI Desktop answers for such a total: an error, or a wrapped number as for a single `whole * currency`. Needs Desktop. S. (2) The drawn
  bench asks questions that DAX has no number for, and counts each as 30 seconds. Its SQL already goes to doubles where a product of two whole numbers may pass 64 bits
  (`is_past`, `xtask/src/engine_unseen/sql.rs`); drawing smaller amounts, or asking `CONVERT(T[currency], DOUBLE)`, would make the question one that all can
  answer. That changes what the bench asks, so the maintainers decide. S.
- **Asked of Power BI Desktop 2.161.851.0 (2026-12-28, [the session](../dev/desktop-session.md#done-on-2026-12-28)).** **-844674407370955**: the total goes round past the largest amount, without a word, in a query and in a table visual, whose rows and total are drawn. BIcraft refuses it. The maintainers decide: a wrong number as there, or an error in words as here.
- **Where.** `crates/engine/src/preview_currency.rs`, `xtask/src/engine_unseen/asks.rs`.
- **Effort.** S (estimated). **Priority.** P3.
- **Closed 2026-12-28, branch `claude/currency-total`.** The maintainers decided that BIcraft shows the true total, with a note that says it is past the limit of Power BI
  ([dax-functions.md](../formats/dax-functions.md#past-the-largest-amount) says what is exact, what comes after, and why BIcraft departs from Desktop).
  - **The value.** An amount past 64 bits is a value of its own (`V::Large`, 128 bits), made only where an overflow was told before; below the limit the way is the same. The plan by blocks, the general evaluator, the storage engine, the vectors, the kept sums, the
    row-by-row evaluator and the visual calculations give it. Past 128 bits it is an error still.
  - **The note.** `past_currency` and `warnings` in a visual's data, a query's answer and an export's result; under the visual and in a point's tooltip (`crates/render/src/past.rs`), in the visual's description for a screen reader, under a query's result and an export's (`crates/ui/src/past_currency.rs`).
  - **Files.** A calculated column or table that would hold such an amount is an error naming the column and the row; nothing else written changes.
  - **Found on the way, corrected.** Two amounts of over 900 billion that one double stands for were one value in a column made from its rows (a refreshed project, a query's table), so a sum could be some ten-thousandths off for each (`stored_key`, `crates/engine/src/preview_store.rs`). `MINX` and `MAXX` of such
    amounts gave the first met, not the least or the greatest.
  - **Checked.** `every_way_gives_the_exact_amount_past_a_currency`: drawn questions below the limit, at it and past it, of both signs, against sums and products written apart in 128 bits, by five ways, on one thread and four; it was seen failing before each correction.
  - **The drawn bench** asks fixed-decimal totals up to a thousand times the limit again (`MOST_FIXED_SUM`, `xtask/src/engine_unseen/compose.rs`).
  - **A chart drew no value past 10^15** (it drew and wrote 10^15 instead, for any number): it draws up to 10^21 (`MOST_DRAWN`, `crates/render/src/data.rs`). BIcraft's gauge and waterfall still leave out the values past 10^15 and say how many, as their TypeScript does in Power BI.
  - **Known limit.** What is shown is the nearest double, as below the limit: 15 to 17 digits in an answer, 15 where it is formatted. Two amounts below the limit that share a double are still equal by `=`.

### G974. A relationship between many keys takes the most memory of a save (2026-12-28, closed 2026-12-28)

- **What.** Once the encoded files wait on the disk ([G438](../gaps-open.md#g438-a-save-and-a-refresh-hold-the-whole-datamodel-2026-12-23)), what a save holds the most is the keys of a relationship between columns of many values. The drawn model `members` (10 M facts, a dimension
  of some 10 M members) is saved with 3.9 GB at most where its rows take 0.9 and its file 346 MB (measured; 4.4 before that work); half of the twelve seconds of the save go by with them.
- **Why** (read in the code, the parts not measured one by one). The values of both ends are kept as cells beside their ids (`Encoded::entries`, 32 bytes a value, twice that while they are put together), the unique end is written out as cells once more
  (`unique_rows`), then each side's keys are sorted, 24 bytes a key (`Rows::Sorted`, `joined`, `crates/vertipaq/src/system/relationship.rs`).
- **What would do.** Numbers read where they are (`CodedColumn::value`), a key of eight bytes for those of one kind, and the ids found again from the files. M.
- **Where.** `crates/pbix/src/structural.rs` (`end`, `relationship`), `crates/vertipaq/src/system/relationship.rs`.
- **Effort.** M (estimated). **Priority.** P2.
- **Closed 2026-12-28, branch `claude/save-keys`.** The keys are listed nowhere ([storage-engine.md](storage-engine.md#writing-large-tables-2026-12-01), *The keys of a relationship*): those of the many side are
  read a part at a time in the `.dictionary` just written, from their data ids or in the pool of their texts, those of the unique end are its rows, and ten bytes a row, eight when they are close together, find one from the other.
  The drawn model `members` of seed 178781 (2.5 M facts, 10 M members, keys far apart), 4 cores, medians of 6 and 7 turns: a save holds 1.22 GB at most instead of 1.87 and a refresh 1.00 instead of 1.72, in the same time within what one run differs from the next
  ([benchmarks-log.md](benchmarks-log.md#the-keys-of-a-relationship-and-a-projects-refresh-2026-12-28)). The files are the same to the byte. Tests: `every_way_finds_the_first_row_of_each_key` (2,000 drawn cases against a search row by row) and
  `entries_read_back_are_those_of_the_rows`, which now reads the keys of each kind of column from each place they may be in.
- **Left**: the keys of a table that is not written again are still decoded from the stored file, 24 bytes a row of the unique end (`end`, `structural.rs`).

### G916. The rows of a project's last refresh are held twice, once value by value (2026-12-27, closed 2026-12-28)

- **What.** Read in the code, not measured. `.pbi/bicraft-data.bin` is read whole into one value for each cell (`Snapshot`, `crates/data/src/store.rs`, 24 bytes each and the text), which the session keeps (`State::own`) beside the
  columns made of it. Since [G904](#g904-a-table-read-back-from-the-folder-of-kept-tables-is-larger-and-slower-than-the-same-one-loaded-2026-12-26-closed-2026-12-27) those columns are compressed and typed as a load's; the values beside them are what is large.
- **Left.** Read the file into coded columns (`CodedColumn`), or let the values of a table go once its columns are made; then measure a refreshed project of 10 M rows. The form of the file can stay.
- **Effort.** M (estimated). **Priority.** P2.
- **Closed 2026-12-28, branch `claude/save-keys`.** The file is read a piece at a time into coded columns (`read_some`, `crates/data/src/store.rs`), and what it gave of a column goes once a question has it made ready (`OwnRows`). The project of 10 M members, opened again
  and asked, holds 0.83 GB at most instead of 3.12 ([benchmarks-log.md](benchmarks-log.md#the-keys-of-a-relationship-and-a-projects-refresh-2026-12-28)). The form of the file is the same. Tests: `a_column_is_held_once`, `the_tables_not_wanted_are_left_in_the_file`,
  `a_file_written_a_piece_at_a_time_is_the_same_to_the_byte`.
- **Closed 2026-12-28, branch `claude/two-answers`.** In every evaluator, a filter made of what rows lead to says nothing more to the table of these rows while the filter on the rows themselves is there (`crates/engine/src/preview_eval_said.rs`). Once that one is taken away, or lets in more rows because one of its columns is, the other says all it holds.
  The same for a row turned into filters: `SUMX(T, CALCULATE(SUM(T[x])))` left out the rows without a match in the general evaluator and in the plan by blocks. The plan was wrong too in a grouping under the filter (`CALCULATETABLE(SUMMARIZECOLUMNS(T[x], "n", COUNTROWS(T)), T)`) and under `VALUES` of the key.
  A many-to-one relationship that filters both ways was right already: its rows without a match lead to the blank row, which comes back to them.
- **Test.** `a_table_that_filters_itself_keeps_every_row_it_has`, seen failing; the random comparisons no longer leave these questions out.
- **Not seen in Desktop.** The answer follows from what a table is; what a row without a match shows *further on* is [G893](#g893-the-rows-of-a-table-related-one-to-one-turned-into-filters-the-storage-engine-and-the-general-evaluator-disagree-2026-12-26-closed-2026-12-28).

### G932. The plan by blocks needs more memory than the evaluator under a small cap (2026-12-27, closed 2026-12-28)

- **What.** With the plan switched on (`BICRAFT_BATCH=1`, off by default) a question whose memory is capped very low may be refused where the evaluator, which held a row at a time, answered it. The refusal is final since 2026-12-28: it names what did not fit and the cap.
- **Done (2026-12-28, branch `claude/engine-reunion`).** A value that does not fit is asked again for half of the cells, down to one cell under its filters alone, whose scan makes no groups (`Run::scalar`); a few rows of a column are read where they are, not written out whole; one value whose grouped scan does not fit is asked of the store's scan of one value.
  The questions of the tests of memory limits and budgets are answered as without them (caps of some 32 KB); `under_a_cap_the_plan_answers_or_says_what_did_not_fit` asks four questions under seven caps from 4 KB to 1 MB. No question of the draws under a small memory ended otherwise than by its answer or this error.
- **Left.** What lists the groups themselves is made whole: under a cap that does not hold the list of the groups, some 100 bytes each, `TOPN(501, SUMMARIZECOLUMNS(…))` over 1,000 to 30,000 groups is refused where the evaluator read the groups by ranges (`preview_eval_mem_tests.rs`, caps of 8 KB to 1 MB). S to M (estimated).
- **Where.** `crates/engine/src/preview_eval_batch_run.rs`, `preview_eval_batch_grouped.rs`.
- **Priority.** P3: the default cap is hundreds of times what these questions need.
- **Closed 2026-12-28, branch `claude/limits-held`.** The first cells of a grouping (`TOPN`), and the rows shown of an answer that `ORDER BY` sorts and `max_rows` cuts, are listed a range of the values of one column at a time where their list does not fit, the best of each range beside those before (`preview_eval_batch_ranges.rs`);
  in the order asked where that begins with a column of the grouping, so that the first ranges are often all. Test: `the_plan_lists_the_first_cells_by_ranges_under_a_small_cap`, 128 to 512 KB: 218 answered, none wrong, none refused but for the rows of the answer itself.
  What stays refused: a value whose own scan has more groups than the cap holds (some 90 bytes for each member of the column), and an answer that does not fit.
- **Since (2026-12-29, branches `claude/past-memory` and `claude/past-memory-016`).** A count, a condition, an iterator or first rows by any order over groups that a cap does not hold go by parts of the groups ([how](batch-evaluation.md#groups-past-memory)); a value's scan holds nothing for the cells of the other parts. What is left is in
  [G1003](../gaps-open.md#g1003-what-a-hundred-million-rows-show-of-the-plan-by-blocks-2026-12-28).

### G1052. A role left the rows without a match visible, two tables away and over many to many (2026-12-28, closed 2026-12-28)

- **What.** Rows that a role should hide were shown, in every evaluator, in 0.15.0 and since, wherever roles are applied: View as, and the readers of a server held to model roles. Two cases:
  - **A role on the far table of a snowflake** (`Family[Name] = "Bikes"`, sales to products to families): the sales whose product is in no table, or blank, stayed visible, one by one and in every total. A filter written the same way leaves them out.
  - **A role over a relationship of many to many** whose condition a blank meets (`Owner[Level] <= 1`): the rows that match no owner stayed visible.
- **Why.** `cross` (`preview_eval_rls.rs`) kept the blank row of a table between two others whatever the role left of the next one, though that row's key is blank and leads to the blank row there (Desktop, `tests/dax_related_active`); and it gave a blank row to the table of many owners, where a relationship of many to many
  [has none](https://learn.microsoft.com/power-bi/transform-model/desktop-relationships-understand) ("Limited relationships").
- **Found** by the judge of [G1006](../gaps-open.md#g1006-answers-judged-by-engines-that-share-nothing-with-ours-2026-12-28) once it drew roles: 18 of 1,078 questions, and 21 of 900 answers that changed with the hidden rows. None after.
- **Done (2026-12-28, branch `claude/judge-roles`).** The blank row of a many side follows the other side's; a table that is not the one side has none. Tests, seen failing: `a_role_two_tables_away_keeps_no_row_without_a_match` (1,101 for 1), `a_role_over_many_to_many_keeps_no_row_without_a_match` (1,101 for 1).
- **Left.** What Desktop says: [G1053](../gaps-open.md#g1053-roles-and-rows-without-a-match-the-questions-for-desktop-2026-12-28). Whether the published versions need a private advisory ([SECURITY.md](../../SECURITY.md)) is the maintainers' to decide.

### G1039. `ALLSELECTED()` inside a calculation item (2026-12-28, closed 2026-12-29)

- **What.** The item `pct`, `DIVIDE(SELECTEDMEASURE(), CALCULATE(SELECTEDMEASURE(), ALLSELECTED()))`, chosen in a slicer
  (`EVALUATE SUMMARIZECOLUMNS(T[b], TREATAS({"pct"}, G[Name]), "v", [N])`), was refused by every way of evaluating, "measure references nest too deeply": **the visual showed an error**, in 0.15 too.
- **Why.** `ALLSELECTED()` gave the group its slicer's filter back, and a filter set on a group makes it apply again.
- **What settles it.** [`ALLSELECTED`](https://learn.microsoft.com/dax/allselected-function-dax) keeps the filters that come from outside and sets none; an item is its expression
  with the measure in place of `SELECTEDMEASURE()` ([calculation groups](https://learn.microsoft.com/analysis-services/tabular-models/calculation-groups)). The answer is the share. Not seen on Desktop.
- **Done (2026-12-29, branch `claude/share-of-total-item`).** A filter context remembers what each group applied (`Spent`, `preview_eval_calc.rs`); where `ALLSELECTED` goes back to it, it is not applied within itself.
  The same line serves the plan by blocks and the evaluator. [The table of cases](../formats/dax-functions.md#calculation-items-and-what-is-selected-2026-12-29) gives the page each rests on.
  - The first of the two other faults named here, a group with an expression for several items read through an item in the rows of `ALL(G[Name])`, is corrected with it: the plan gave another answer than the evaluator.
  - An item within itself without end is named in its error.
  - Corrected on the way: a visual filter that keeps the first N by a measure read `ALLSELECTED()` as if no slicer, page or report filter were there, the choice of an item included.
- **What is left** is a question of its own: [G1062](../gaps-open.md#g1062-what-allselected-goes-back-to-when-it-is-another-calculation-item-2026-12-29).

### G1033. A calculated column computed in the session keeps the day it was computed on (2026-12-28, closed 2026-12-29)

- **What.** A calculated column that the stored data do not hold is computed once for the model and the data (`computed` in `crates/engine/src/preview.rs`), whatever `as_of` a later question gives and whatever day it is. Seen with `bicraft-cli mcp` on a column `YEAR(TODAY())`
  added and not saved: asked with `as_of` 2020-01-01, then 2023-05-05, then without, it is 2020 each time, where `YEAR(TODAY())` in the question itself follows. An application left open overnight shows yesterday's in the same way. A calculated table computed here is
  dropped with the model alone too (`drop_computed_tables`; read, not run).
- **Why it is not a line.** What the storage engine keeps of the column's scans, the report's aggregations and what a window last showed go by the same key: all are to go with the day when the column, or what it reads, asks for it (`Moments` finds it for the visuals).
- **Left.** As above. S to M (estimated).
- **Priority.** P2: a wrong figure, only for a column not saved or not refreshed yet, in a session that changes its day.
- **Closed 2026-12-29, branch `claude/faults-left-016`.** What a column or a table computed in the session reads of the clock is noted while it is computed, wherever that is: a query, a visual, another evaluation beside, a background sum (`ReadClock`, `preview_moment.rs`). An evaluation asked at another day, or at another minute
  where `NOW()` or `UTCNOW()` is read, or at another `as_of`, drops what was computed, with the scans, the sums, the relationships and the answers made of it (`State::follow_clock`); a model whose columns read no clock pays nothing. A page that shows such a moment is another one each minute, and what a report last showed is not given
  the next day where a column computed here reads the day, nor kept where one reads the time (`computed_here`, `preview_last.rs`). Under a role the rows kept are those of the session's clock, whatever `as_of` a question names, and such a column stays with them: a reader cannot see the rows of tomorrow by naming it.
  Tests, seen failing: `what_is_computed_here_follows_the_day`, `a_window_left_open_shows_the_new_day`, `a_moment_computed_here_is_of_the_minute`, `roles_keep_the_rows_of_the_day_it_is`, `a_session_answers_at_any_time_as_one_just_opened` (drawn: columns, tables and measures one through another, eight times around three midnights, four `as_of`),
  `the_next_day_asks_again_what_reads_a_column_computed_here`.

### G959. Two figures of the engine as it is that a page shows wrong (2026-12-28, closed 2026-12-29)

- **What.** Met by the comparison of [G958](#g958-every-page-we-have-drawn-by-both-engines-what-is-left-2026-12-28-closed-2026-12-31), in the evaluator; the plan by blocks (`BICRAFT_BATCH=1`) gives the right one in both.
  1. **A time function over a date column of the calendar that is not its key**, in groups, under a filter on the key. On the template `retail` (as of 2026-06-15): `EVALUATE SUMMARIZECOLUMNS(Store[Weight], TREATAS({DATE(2025,1,13)}, 'Date'[Date]), "a", CALCULATE(COUNTROWS(Sales), DATESBETWEEN('Date'[MonthStart], BLANK(), MAX('Date'[MonthStart]))))`
     gives 2 for the weight 9, the sales of the day; asked alone, `CALCULATETABLE(ROW(…), TREATAS({DATE(2025,1,13)}, 'Date'[Date]), Store[Weight] = 9)`, the same engine gives 22, the sales of the month, which the plan gives in both. Under a day of March the groups are right. Also `TOTALYTD` over `'Date'[WeekStart]` (template `support`).
  2. **A dynamic format under a top N of the visual** whose measure reads `ISINSCOPE`: the filter keeps other members for the formats than for the values, and the format is that of a cell without rows (`"0.00"` for a month of 762,711 whose format string is `IF(SUM(…) > 500, "#,0.0 ""big""", "0.00")`).
- **Also, told and not wrong by itself.** When the time a visual may take stops the evaluation of a chart's categories without its legend, the chart is sorted by its pieces and says nothing (seen with 4 s, a measure over the average of each customer).
- **Left.** Not corrected: the evaluator leaves with 0.16.0, and what drew them asks the days that the facts lead to since then. Which of the shapes of the engine answers the first was not looked for; neither was asked of Power BI Desktop.
- **Priority.** P2: a wrong figure, on wordings few people write.
- **Closed 2026-12-29, branch `claude/faults-left-016`.** Both are right by the plan by blocks, the engine of 0.16.0, by every way of asking: a query, a measure, one cell alone, a visual, its page as a server gives it, a question asked of a shared session, an exported file, on three days of the template `retail`, beside the sales counted by
  their dates alone; and the format of each month under a top N that reads `ISINSCOPE` is that of the value beside it. Tests: `days_by_a_column_that_is_not_the_key_are_those_of_the_month`, `a_format_under_a_top_n_is_that_of_the_value_shown` (`preview_eval_batch_review_tests.rs`). They guard what is right: nothing was changed for them. The evaluator that leaves keeps both faults.
  The note that a chart sorted by its pieces owes its reader when its time is over is in [G1084](gaps-done.md#g1084-the-open-faults-of-priority-1-and-2-tried-before-0160-2026-12-29-closed-2026-12-31).

### G1067. A server nobody asks goes on holding what its questions freed (2026-12-29, closed 2026-12-29)

- **What.** After several questions at once, a server held memory that no question used any more, for as long as nobody asked again: 641 and 465 MB eight seconds after eight askers of heavy questions had left, where it held 121 and 136 before them (5 M rows, a limit of 1 GB, two runs); 284 and 234 since. The share of [G961](../gaps-open.md#g961-a-server-asked-by-several-takes-more-memory-than-its-limit-for-moments-what-is-left-2026-12-28) that lasts.
- **Why.** The allocator keeps for each thread what it freed, and only that thread can give it back: nobody asked the workers. And it gave pages back 2 MiB at a time, not to split the system's huge pages: between the lists of several questions they seldom are wholly free.
- **Closed 2026-12-29, branch `claude/server-on-plan`.** Once nobody has asked for a second, each worker is asked to give back what it holds (`bicraft_engine::give_back_memory`, `crates/mcp/src/http/rest.rs`), and `bicraft-cli serve` lets huge pages be split (`give_back_small_pages`). Linux only: elsewhere
  the system's allocator is used.
- **Test.** `a_server_nobody_asks_gives_its_memory_back` asks a real server four questions at once and reads what its process holds: seen failing with either half taken out.

### G1076. The merges of 0.16.0 read again (2026-12-29, closed 2026-12-29)

- **What.** The fifteen merges of `lead-merge-1225c` since 310ce9807 were made again (`git show --remerge-diff`) and what was committed was compared with what git gives: each hunk settled by hand was read; for every file, each line that a side added and
  the merge has not, or has twice, was listed; so was each test. The same count was made of the 38 merges between 053c3349 and 310ce9807, and the conflicts of their code were read; of the eleven merges with conflicts inside the branches, the tests were counted and most of the code read.
- **No line of code that a side needs is lost, and one test is gone**, with reason: `ranks_of_rows_that_tie_are_read_once` counted the way of `limits-held` to rank rows that tie, where the way of `review-016-engine` was kept, which has its own tests (`rows_equal_to_one_another_are_read_once_for_the_rank_of_all`, `the_ranks_of_many_rows_stop_at_the_limit`).

  | Merge | Branch | Settled by hand, in code | Verdict |
  |---|---|---|---|
  | cb979fd3 | `switch-on` | the measure a stopped question names; the endless questions of the server's tests | sound: `in_named` serves both places that name one |
  | 65bb530a | `two-answers` | `MIN` and `MAX` of an amount and a whole number, a table as its own filter | code sound; **the table of points asked again was lost** from G866: back |
  | b6fe298d | `visuals-scroll` | none (an export written twice, taken out) | sound |
  | 7a0ee7c2 | `hundred-million` | none | **a line of G490 was lost**: back |
  | cc841005 | `review-016` | none | sound |
  | ab78a053 | `judge-outside` | list of test modules | sound |
  | f69b6336 | `last-before-switch` | expected errors of a test | sound |
  | 91d54784 | `desktop-values` | order, keys, sums and averages of amounts | **amounts past the largest one, of the other side, tie in `RANKX` and in a visual's order**: corrected; eleven closed gaps written twice: once now |
  | 650c191b | `seams` | sizes read by `Seam`, the part of a hash | sound |
  | beabcdf9 | `direct-query-plan-2` | who sees a blank row, a condition of one side | sound |
  | d144e91d | `wrong-answers-outside-measures` | comments and errors of tests | sound |
  | def6d0aa | `upgrade-from-0-15-2` | how a judged question says that it is refused | sound: one word, `refused`, in the file and the test |
  | 61e06bb5 | `review-016-engine` | a size made a `Seam`, list of test modules | sound |
  | d92b9ada | `ready-to-tell-016` | none | sound |
  | bf96528b | `limits-held` | ranks of rows that tie, cells listed by ranges beside the blank row of DirectQuery | sound; one test gone, above |

- **Corrected: two lots that changed amounts in two places.** `currency-total` made amounts past 922 trillion exact; `desktop-values` had ranks and orders go by ten-thousandths. Neither knew of the other:
  - `RANKX` gave one rank to amounts past the largest one that share a double, by the plan and by the evaluator (`rankable`, `place_of`); `RANK` tells them apart. Its test, `amounts_of_one_double_keep_their_places_beside_other_numbers`, was seen failing in every way.
  - A visual sorted by such amounts left them in the order of its groups (`Numbers::place`, `preview_columns.rs`): `a_visual_sorts_amounts_of_one_double`, seen failing.
  - Past twice the largest amount, all of one double tied (`currency::beyond`, gone: `wide_place` serves every size), and an amount was after the decimal number equal to it: `a_number_equal_to_a_large_amount_has_its_place`, seen failing.
  - `TOPN` by amounts with a decimal number among them kept those of one double as ties, in the evaluator alone (`TopKey::read`).
  - A column of over 4,096 different amounts, some past 900 billion a ten-thousandth apart, was sorted by its doubles for a visual, a slicer or an axis (`a_number`, `preview.rs`, which says that it orders as `cell_sort_key`). It is sorted by its ten-thousandths, without a comparison as before: `a_column_of_amounts_of_one_double_is_in_order` and a kind more in `numbers_sort_as_their_comparisons_do`, found by seed 91520249.
- What a new seed found of the joined tree beside this is [G1077](#g1077-what-two-lots-set-against-each-other-found-by-a-new-seed-2026-12-29-closed-2026-12-29).
- **The docs.** Besides the lines above: two entries of the progress log were there twice; seven gaps said that the plan by blocks is off by default, or left what is done; the changelog told G894 twice. Times beside another engine were in four lines of the log of 2026-12-06 and 07: gone.

### G1077. What two lots set against each other, found by a new seed (2026-12-29, closed 2026-12-29)

- **What.** Seed 91520249, 800 cases a family, asked of the joined tree of 0.16.0 ([G1076](#g1076-the-merges-of-0160-read-again-2026-12-29-closed-2026-12-29)), and one of its tests that failed: five faults. The first four are each where a lot counts on what another changed; the last one is older. 1,475 tests that read a seed: 1,464 passed, 8 ignored, 3 failed, for the sort of G1076 and the last two here.
- **A group's rows under another relationship** (`two-answers` beside the rows asked one by one). `SUMMARIZE(Sales, Cal[Month], Sales[Prod], "v", CALCULATE(COUNTROWS(Sales), USERELATIONSHIP(Sales[Ship], Cal[Date])))` counted 8 rows for 5 where the rows of the cells are more than are joined at once (16.7 million, or whatever makes the plan ask a row
  at a time), in a model with a one-to-one relationship: the days that the group's rows lead to were taken for said by the rows themselves. They are not where the relationship in use is not the one that led them there (`Ctx::leads_elsewhere`, asked by `Run::settled_from` as by `Ctx::implied`).
- **An average over a column that the question makes** (`desktop-values`, which gives an `IF` of an amount and a whole number the type of the amount). `AVERAGEX(SELECTCOLUMNS(Sales, "x", IF(Sales[Qty] > 3, 1, Sales[Amount])), [x])` gave 61.63980378 for 61.6398: the rule was asked of the body of the iterator, not of what makes the column it reads
  (`Planner::by_branches`, held with the column: `TCol::by_branches`). Tables of `ADDCOLUMNS`, `SELECTCOLUMNS`, `ROW`, `SUMMARIZE` and `SUMMARIZECOLUMNS`, in a variable too.
- **A question refused among others, whose columns are not read yet** (`limits-held`). Asked again in its turn, it waited for the memory that the others give back where it works, not where it reads a column: it was refused a second time (`Ctx::room_comes_back`). `a_question_refused_among_others_is_answered_in_its_turn` failed on the joined tree, each time, since no question was refused any more:
  its columns were read, and the lots merged beside it need less room than letting go of them gives. It asks now of a file whose columns are not read.
- **A table of columns filtered by a measure that a blank passes, over DirectQuery** (`desktop-filters`, G355). `Prod[Name]` and `Cal[Month]` where `[Held] < 1`, `[Held]` of the stock: the source grouped the stock, which has none of the pairs that the sales have, and the table was empty. `listed_table` left out every filter on a value, true until G355: it leaves out those that no blank passes.
- **A title coloured by an aggregation of its own, over DirectQuery**. The highest quantity as the title's colour, the quantity shown nowhere: the source groups the rest and the colour is not there, unsaid. The rows are read. The code is that of before these lots: only the new seed is new.
- **Tests**, each seen failing: `a_filter_on_another_table_lists_the_combinations_of_the_table_that_relates_them`, `a_title_coloured_by_an_aggregation_has_its_colour_over_a_source`, `the_cuts_that_answered_otherwise_answer_as_the_general_evaluator`, `a_branch_beside_an_amount_is_one`, `a_question_refused_among_others_is_answered_in_its_turn`.
- **Not asked of Power BI Desktop**: the first follows from what a table is as a filter, the second from what Desktop 2.161.851.0 answered of the same `IF` in the iterator itself.

### G1140. The browser app drew the whole page at every frame of the wheel (2026-12-29, closed 2026-12-29)

- **What.** In the browser app a frame of the wheel over a table of 100,000 rows took 33 ms of the page's thread, twice what a screen of 60 Hz gives, in 0.15.2 as in 0.16.0; a frame of a resize on a page of 20 visuals 40; one frame in twenty of a zoom more than a second. The window has a thread that draws the page, a browser has not.
- **Why.** Seven tenths of the time went to the layers a visual is drawn on: each pixel of each layer, clear or not, went through the floating-point pipeline of `draw_pixmap`, and what lies beneath was copied a pixel at a time. A resize also copied the whole report's data twenty times a second, and the page's texture was made again at each picture.
- **Closed on 2026-12-29 (branch `claude/browser-as-smooth-as-the-window`).** 15.8 ms for the wheel where the version before took 41.1 on the same machine by turns, 6.7 for 52.2 in a resize ([figures and parts](ui-perf.md#the-browser-app-at-the-screens-rate-2026-12-29)). The window and the browser draw with the same code. Pictures, hits and texts are the same to the bit.
- **Seen otherwise.** In the browser a page being zoomed is stretched, as in the window while its thread draws, and is sharp 0.12 s after the zoom rests.
- **Memory.** The eight pages kept could each hold a page at 400 % (59 MB): they hold 30 million pixels together now, the last two always. The 36 MiB more at the end of a report of a million rows are held by nothing in the app.
- **For an agent.** `ui.inspect` says where the page is in the window (`pageAt`).
- **Tests**, each seen failing without its change: `a_layer_is_laid_over_as_a_pixmap_is_drawn`, `a_text_drawn_again_is_the_same_picture`, `the_runs_kept_are_bounded` (`crates/render/src/canvas.rs`), `a_texture_is_sent_what_changed_of_the_page`, `a_page_is_drawn_once_its_zoom_rests`, `the_pages_kept_hold_a_bounded_number_of_pixels` (`crates/ui/src/pages.rs`), `a_page_is_drawn_the_same_from_what_a_resize_copies`. The gestures: `the_page_by_gesture`.
- **What is left** is [G1091](../gaps-open.md#g1091-the-window-by-gesture-what-is-left-2026-12-29).

### G1090. A line over a million rows was three times slower in the tree of 0.16.0 (2026-12-29, closed 2026-12-29)

- **What.** The window and the browser app of 0.16.0 beside those of 0.15.2, gesture by gesture ([figures](ui-perf.md#the-window-by-gesture-0152-and-0160-2026-12-29)). One gesture was slower: a line over 1,000,000 rows, 280 ms to 769 ms. No release had it.
- **Why.** Since [G926](#g926-what-evaluates-dax-in-the-product-and-still-asks-the-old-evaluator-with-the-plan-switched-on-2026-12-27-closed-2026-12-27) the points of a continuous axis are chosen from the rows the plan by blocks evaluated: each value of the axis was hashed to be told apart, written as JSON, told apart again and sorted, though the rows come sorted; each point was read again for each number of bins tried.
- **Closed on 2026-12-29 (branch `claude/window-speed-016`).** 259 ms, beside 249 for 0.15.2, five runs each by turns. `ColumnRows::axis` (`crates/engine/src/preview_columns.rs`) numbers a rising column without a lookup and gives its places; `keep_numbered` (`crates/render/src/sampling.rs`) takes them so, reads each point once and does not sort places that rise. The evaluator's own way (`preview_axis_codes.rs`) stays off.
- **To compare again.** `cargo xtask ui-speed --same-suite` drives an earlier version with today's tests; `BICRAFT_BROWSER_CLI` does so in the browser.
- **What is left** is [G1091](../gaps-open.md#g1091-the-window-by-gesture-what-is-left-2026-12-29).

### G1109. A visual whose question is refused under a filter shows the figures without the filter (2026-12-29, closed 2026-12-29)

- **What.** Where the filters of a page, a report or a slicer made a question one that BIcraft refuses ("not supported", or too many rows made by the query), the visual was asked again without any filter, and showed those figures under a badge of three words, "filters ignored" (`compute_data`, `crates/engine/src/preview.rs`). A card read the total of every town where Paris was chosen. A PDF did it too: its answer counted the visual as drawn, with the reason in its note, not among `visuals_not_shown`.
- **Decided on 2026-12-29**: where an evaluation is refused, the visual says why in place of the figures; a condition that cannot be read keeps the badge, so that a file made by a newer Desktop still opens.
- **Closed on 2026-12-29 (branch `claude/filters-never-dropped-016`).**
  - The question asked again without its filters is gone, and so is the one asked without its measure filters: what is asked again leaves out only conditional formatting and error bars. A top N or a selection that the evaluator gives up on, and a filter on a column the model does not have, were left out one at a time in the same way: they refuse the visual too (`outer_ctx`).
  - A decomposition tree applied a measure filter only on the measure it analyses, and left out any other: it computes them.
  - A slicer whose blank item could not be looked for, its filter refused, left it out without a word: it says "Items missing". Found by the drawn test.
  - The badge says what it means: it no longer shows for items with no data that could not be listed, and shows on maps and on the estimate of a key influencers visual, which said nothing. `report.render`, `report.export_pdf` and `report.print` count these visuals in `visuals_filters_ignored` and name them; `visual.analyze` and `visual.export_data` warn.
  - **What says why now, and showed other figures before**: a filter on a column that the model does not have; a measure filter or a top N by a measure that BIcraft does not compute; a question past its limits once filtered (combinations, work), a top N past 20,000 values that have no way of their own, a selection over unrelated tables past 1,000,000 combinations. Under the limits that ship, no drawn question is one of these: 175 tables over 25,000 rows, by measure filters and top N, dressed or not, are all answered; and the old way, put back and recorded, was taken by none of the visuals of 111 other tests of the engine, those drawn over imported and DirectQuery tables among them. So no refusal was there to correct.
- **Tests**, each seen failing with the old way put back: `a_filtered_visual_shows_its_figures_or_says_why` (60 drawn visuals, one question refused at a time for want of time, of combinations, of work and of memory, then small limits: with the question without filters put back 57 answers are wrong, with the one without measure filters 63), `a_tree_is_filtered_by_a_measure_it_does_not_analyse`, `an_estimate_without_one_of_its_filters_says_so`, `an_answer_names_the_visuals_whose_filters_were_left_out`. `filters_over_many_members_are_applied` holds that filters of every day are not refused.
- **What is left** is [G1134](../gaps-open.md#g1134-a-filter-that-could-not-be-read-or-applied-what-is-left-2026-12-29).

### G1082. A measure under `USERELATIONSHIP` in a `SUMMARIZE` of filtered rows is wrong where its join is cut in halves (2026-12-29, closed 2026-12-29)

- **What.** By the plan by blocks, `EVALUATE SUMMARIZE(FILTER(Sales, Sales[Qty] > 0), ROLLUP(Cal[Year], Sales[Paid]), "v0", [YTD] + SUM(Sales[Qty]), "v1", [Shipped])`, where `[Shipped]` is a sum by an inactive relationship of days, gives 482 and 502 for 142 and 161 when the most rows of a join (`batch::run::MOST_AT_ONCE`) are drawn at 31 or 50.
  The same with `SUMMARIZE(ADDCOLUMNS(FILTER(Sales, …), …), …)` at 2 and 3. No error, no warning. 482 and 502 are half of the `v0` of these rows: it looks as if the filter by the inactive relationship were lost for a part or a row alone (not looked into).
- **Where it could show.** In the product the bound is 16,777,216 rows: a question whose cells see more together is cut so. Not tried at that size, so not known to be met by a report; nor by which way the answer goes wrong.
- **Since.** Before G1058's work: `lead-merge-1225c` at adad2085 fails the same three tests on the same seed.
- **To see it.** `BICRAFT_FUZZ_CUTS=3 BICRAFT_FUZZ_SEED=90417733 BICRAFT_FUZZ_CASES=120 cargo test -p bicraft-engine --lib refused_tests::what_was_refused` (three of four fail; a minute and a half). Without `BICRAFT_FUZZ_CUTS` nothing fails.
- **What was left.** Find where a half or a row alone loses the relationship (`Run::halves`, `Run::alone`, `preview_eval_batch_single.rs`), keep the question as a test, and ask it over more than 16 M rows. S to M (estimated).
- **Priority.** P1: a wrong figure without a word, if a report can reach it.
- **Why.** The plan notes which filters are made of the same rows of a table: on that table, those on the tables these rows lead to say nothing more (G893). A row asked alone noted it with the relationships its measure had turned on, not with those the rows had been followed by.
  The filter on the days of the active relationship was then taken for what the rows said by the inactive one, and left out. No part of a frame loses its relationships: only a row alone writes its filters again.
- **Closed 2026-12-29, branch `claude/halves-keep-relations`.** What a filter is made of carries the relationships it was made under (`Origin::rels`, `preview_eval_batch_rows.rs`), and a row alone notes those.
- **A report could reach it.** Three things together: a one-to-one relationship somewhere in the model (nothing is noted without one), a group of more than 16,777,216 rows of the table that filters, and a measure under another relationship.
  Over 60 million rows (a synthetic model of 129 rows said again), `SUMMARIZE(FILTER(Sales, …), Sales[Paid], "v", [Shipped])` gave figures 31 and 40 times too large; right since, in the same time (5.4 and 5.2 s, one run each, a test build, 4 cores).
  Under a memory limit, 2 million rows, nine limits from 8 to 80 MB: right or refused, before and after. The engine that has the fault was in no published version.
- **Looked at, and right.** Halves, the ranges of a long list, cells kept, and the scans shared by several values (`preview_eval_batch_shared.rs`) carry or compare the relationships and the calculation groups.
- **Tests, seen failing without the change.** `the_cuts_that_answered_otherwise_answer_as_the_general_evaluator` (its three new questions) and `a_relationship_turned_on_is_kept_wherever_a_join_is_cut`, drawn: `USERELATIONSHIP` and `CROSSFILTER` in cells and rows, with roles and calculation groups.
  One of three draws of the cuts now cuts the joins down to a row alone. `asked_over_many_rows` (ignored, a tool) asks any question over as many rows as wanted.

### G1079. Found beside the lines slower than in 0.15.2 (2026-12-29, closed 2026-12-29)

- **What.** Faults seen on `lead-merge-1225c` at 55b17710 that `claude/slower-lines-016` did not make nor correct.
  1. **Past 5 million combinations, a table with a value that is there without a row lacks members.** With `[Always]` (a count plus 0): `Prod[Name]`, `Sales[Qty]`, `[Always]`, under a filter `Sales[Qty] > 0` and relationships filtered both ways, the first rows leave out the blank product that the whole table shows. `Walk`
     (`preview_eval_first.rs`) takes the members that the filters leave (`eng.mask(base, t)`), where the whole takes those that the filters on their own table leave (`Narrowed::OwnWithPartner`). Seen by lowering the cap: 4 of some 1,400 drawn tables past it. S (estimated).
  2. **Sorted by a value, rows of equal values come in another order past the cap** than in the whole table (three amounts of 90,000,000,000,000): seeds 31479 and 1041 of `the_first_rows_of_a_visual_are_those_of_the_whole`, 1,600 cases. The order of a tie is told by the walk there, by the list elsewhere. S (estimated).
  3. **`a_question_refused_among_others_is_answered_in_its_turn` fails**, "no question was refused among others", on the base too, alone and with others, Linux, 4 cores: the test no longer sees a refusal ([G961](../gaps-open.md#g961-a-server-asked-by-several-takes-more-memory-than-its-limit-for-moments-what-is-left-2026-12-28)). Why was not looked into.
  4. **Two answers that two ways give apart**, drawn with seed 8772921, 480 cases, the same on the base: a slicer of `Prod[Name]` under `Sales[Qty] > 2` and `[Units] > 5` lists the blank name from a PostgreSQL source and not from the rows imported (`a_fake_source_answers_as_its_rows_imported`, seed 8772951); two points of one amount
     (90,000,000,000,000) of a continuous axis come in another order (`every_way_to_a_continuous_axis_draws_the_same_points`, seeds 8772955 and 8772957).
  5. A file named `1` at the root of the repository, the steps of a timing, was committed by 7c6cede7: to be removed.
- **Closed on 2026-12-29 (branch `claude/last-faults-016`, on `lead-merge-1225c` at 637990e2).**
  1. The walk takes each table's rows as the whole table does (`Engine::narrowed_to`, asked by `combos` and by `Walk::new`): those that the filters on its own columns leave where it is joined one to one to another. 18 wrong tables of 3,200 before (seeds 31479 and 1041), none after.
  2. The amounts of one double were put in order by G1076, merged since: both seeds give no other order. **Another cause was there**, of the tree of 0.16.0 alone: a table by a column of a dimension, then by a column of the facts that is sorted by another with one value for several of its own (`Tag` by `Paid`). Its first rows came from the facts of the first values of the dimension, where the values
     that tie have other first rows than among all the facts: what a page showed changed order when it was scrolled. 52 differences over 1,600 drawn tables. Such a table lists its combinations whole (`values_tie`, `Met::rows_before`).
  3. Corrected by [G1077](#g1077-what-two-lots-set-against-each-other-found-by-a-new-seed-2026-12-29-closed-2026-12-29), merged since.
  4. The source is the one that was wrong: a list under a filter on a measure leaves out the member of the rows without a match, whatever its value ([G778](#g778-what-desktop-shows-of-a-partners-blank-member-under-a-measure-filter-2026-12-24-closed-2026-12-28)). Grouped by the name alone, the source gives one group to a product without a name and to a sale without a product: where such a
     group is there, and there only, it is asked again with the product's key (`blank_group`, `preview_dq_agg.rs`). The two points of one amount: G1076, 480 cases from seed 8772921 agree.
  5. The file is gone.
- **Tests**, each seen failing without its part: `a_value_there_without_a_row_keeps_every_member_past_the_cap`, `rows_of_equal_places_come_in_one_order`, `a_list_filtered_by_a_measure_leaves_out_the_rows_without_a_match_over_a_source`. `the_first_rows_of_a_visual_are_those_of_the_whole` no longer leaves `[Always]` out, draws three more values that are there without a row, and compares a page further down
  and the file of an export.
- **What is left** is a table sorted by a value past the cap, refused where values tie: [G1109](gaps-done.md#g1109-a-visual-whose-question-is-refused-under-a-filter-shows-the-figures-without-the-filter-2026-12-29-closed-2026-12-29).

### G929. A crafted message can cut the Linux app off from the session bus (2026-12-27, closed 2026-12-29)

- **What.** `zbus` before 6.9.0 stops reading its connection at a message whose header has a field it does not know (RUSTSEC-2026-0724, published in December 2026). `cargo deny` fails on it since 2026-12-27.
- **Reach.** The Linux desktop app only, from a program of the same user's session: the screen reader's link and the contrast preference stop until the app is restarted. No file is read or written by it. The CLI, the server, Windows, macOS and the browser do not have the crate.
- **Where.** `apps/bicraft-desktop/src/contrast.rs`, `Cargo.lock`.
- **Priority.** P2.
- **Closed 2026-12-29.** The authors of `zbus` corrected version 5 too: 5.19.1, published on 2026-12-28. Both lock files (`Cargo.lock`, `fuzz/Cargo.lock`) take it, with `zbus_macros` 5.19.1; nothing else moves, and AccessKit no longer has to go to `zbus` 6 first. No test of our own: the fault and its test are in the library, and `cargo deny` tells when the version is a faulty one.

### G948. First runs that cost more with the plan by blocks than without it (2026-12-28, closed 2026-12-28)

- **What.** With the plan by blocks, the first run of every question of sixteen models of 10 M rows takes about twice what it takes with the switch off (33 s and 16 s, one round, seed 663956, a release build, 4 cores; the model of insurance claims apart, one of whose questions is refused
  either way, [G820](#g820-a-product-whose-total-is-past-a-currency-2026-12-25-closed-2026-12-28)). No answer is wrong.
- **What costs it.**
  1. **A running total over a calendar of many days**, `FILTER(ALLSELECTED('Date'[Date]), …)`: 2.2 to 4.4 s for 0.005. **Done** the same day on `claude/first-to-load`: the condition is one of the store's ([batch-evaluation.md](batch-evaluation.md)).
  2. **The first 502 groups of a visual by two or three columns, most of whose groups are not shown** (`TOPN(502, SUMMARIZECOLUMNS(…), <the columns>)`): 0.6 to 2.3 s for 0.01 to 0.2 on eight of the models. The evaluator makes the rows of the first groups alone; the plan makes them all.
  3. A period beside its sum (`SAMEPERIODLASTYEAR` by month): 0.17 to 0.24 s for 0.01 to 0.02 on two models.
- **Left.** Points 2 and 3. L and S (estimated). `FILTER(ALLSELECTED('Date'), …)`, over the table, was not looked at.
- **Where.** `crates/engine/src/preview_eval_batch_pages.rs`, `preview_eval_batch_dates.rs`, `preview_eval_batch_plan.rs`.
- **Seen on the joined tree (2026-12-28, branch `claude/desktop-values`).** What a list only shows is read in its rows alone by the evaluator (`preview_eval_shownrows.rs`, lot `cold-list`); with the plan by blocks on, the whole columns are read: `a_list_reads_what_it_shows_in_its_rows_alone` failed with the switch on once the two branches were joined, before this lot's changes.
  Corrected the same day in the plan ([G998](#g998-a-short-list-of-a-file-read-cold-reads-a-column-whole-with-the-plan-by-blocks-2026-12-28-closed-2026-12-28)): the test asks it again.
- **Priority.** P2: before the plan is switched on.
- **Closed 2026-12-28, branch `claude/first-rows-plan`.**
  - *Point 2*: the plan makes the first groups alone, by the rule of the evaluator and past it ([The first rows of many groups](batch-evaluation.md#the-first-rows-of-many-groups)); what is left is [G992](../gaps-open.md#g992-the-first-rows-of-a-large-grouping-with-the-plan-by-blocks-what-is-left-2026-12-28).
  - *Point 3*, a period beside its sum: nothing to correct. Asked first of a process of its own (`first_runs.py --apart`), the question takes with the plan about what it takes without it: `ledger` 0.22 s with it, 0.21 without; those of `staff` and `members` a few hundredths of a second either way.
    What was seen is the wait for a column that is being made ready behind, which falls on whichever question comes first.
  - The first run of every question, `events`, `members`, `gauges`, `claims`, `stock` and `scenes` at 10 M rows (seed 466994): 14.2 s with the plan, 17.6 without it (8.9 and 8.8 but for one question of `stock`); `ledger`, `members` and `staff` of seed 663956, 3.8 and 4.6.
- **Since (2027-01-01, branch `claude/left-on-branches`)**, a last commit of `last-before-switch`: the sum of the last day of each month (`LASTNONBLANK`) was read under a filter on those days, which skips hardly a row unless they are stored by day, so the month before or the year to date asked next read every row again. Every day is
  read and kept where that filter would not spare half of the rows, the days make few groups and no scan is made for other days beside (`days_kept_whole`, `preview_eval_batch_lists_store.rs`). Test: `the_last_days_of_the_months_leave_the_days_for_the_periods`. Not timed again on the joined code.

### G1156. A converted model without its data source version loses its tables in Desktop (2026-12-29, closed 2026-12-29)

- **What.** Seen in Power BI Desktop 2.161.851.0 on 2026-12-29 ([the session](../dev/desktop-session.md#done-on-2026-12-29)): `bicraft-cli convert model.bim model.pbix --format pbix`, of a model without `defaultPowerBIDataSourceVersion`, opens with its values, and all the tables of Power Query go when it is refreshed.
  The same file with `"powerBI_V3"` is refreshed as it should. The models that BIcraft creates have the property.
- **What to do.** Add `powerBI_V3` where a model whose tables are Power Query's is made into a PBIX or a project without it, and say so in the answer. S (estimated).
- **Closed 2026-12-29**, branch `claude/the-rest-as-desktop`. A model with Power Query partitions that says no version, or the default `powerBI_V1`, is given `powerBI_V3` when it is made into a PBIX, a PBIT or a project of either format, and the answer's warnings say so (`with_source_version` in `crates/engine/src/convert.rs`); a workbook's Power Pivot model too. A version said, `powerBI_V2`, is kept, and a `.bim` saved as a `.bim` is not changed.
  `a_model_file_made_into_a_pbix_or_a_project_says_its_data_source_version`, seen failing. A file converted by an earlier version is put right by converting it again. Not opened in Desktop since.
- **Priority.** P2: rare, and the tables of who meets it are gone.

### G1157. An empty list in a model file refuses its saving as a PBIX (2026-12-29, closed 2026-12-29)

- **What.** A `.bim` with `"roles": []` or `"relationships": []` is refused as a PBIX ("property `roles` changed"); without the empty list it is saved. Found by the Desktop session of 2026-12-29.
- **What to do.** An empty list is no list (`crates/metadata/src/apply.rs`). S (estimated).
- **Closed 2026-12-29**, branch `claude/the-rest-as-desktop`. Every empty list of the public TMSL schema is read as absent before the model is compared with the one stored, at any depth (`without_empty_lists` in `crates/metadata/src/defaults.rs`); those inside a value that is a document of its own are kept.
  `an_empty_list_of_a_model_file_is_no_list` writes some thirty of them, on the model, a table, a column, a measure, a hierarchy, a level and a partition, and reads the PBIX again; seen failing.
- **Priority.** P3: the refusal is in words and loses nothing.

### G988. Numbers, moments and filters: what the next Desktop session is to tell (2026-12-28, closed 2026-12-29)

- **What.** What Desktop answered on 2026-12-28 is followed (branch `claude/desktop-values`); these are the cases beside its questions, where BIcraft goes by the same rule or keeps what it had. None is known to be wrong. `At` is a column of moments, `At` = 2025-03-01 23:59:59.7 in its one row; `Prod` has products without a category and `Sales` a product that `Prod` does not have.

| | Question | BIcraft | The other reading |
|---|---|---|---|
| 1 | `FORMAT(MAX(M[At]), "yyyy-mm-dd hh:nn:ss")` and `HOUR(MAX(M[At]))`, `DAY(MAX(M[At]))` | `2025-03-02 00:00:00`, 23, 1 | `2025-03-01 00:00:00`, or 23:59:59: the time alone turns |
| 2 | `MAX(M[At]) & ""`, and the column in a table visual with the format `hh:nn:ss` | the text rounds as `FORMAT`; the visual writes 23:59:59 | both cut, or both round |
| 3 | `HOUR(TIME(14, 0, 0) - 0.0004 / 86400)` | 14: the nearest millisecond first | 13: cut from the double as it is |
| 4 | `ROUND(2.4999999999999996, 0)`, then `ROUND(2.3 * 1.15, 2)` | 3 and 2.65: by 15 digits | 2 and 2.64: by the shortest text that gives the double |
| 5 | `VAR a = CURRENCY(90000000000000) + CURRENCY(0.0002) VAR b = CURRENCY(90000000000000) + CURRENCY(0.0001) RETURN a = b` | FALSE: by ten-thousandths, as the ranks | TRUE: by doubles |
| 6 | `CALCULATE(STDEV.S(S[Amount]), S[Id] = 1)` of a fixed decimal number, of one row; then `ISBLANK` of it | a blank | an error, or not a number |
| 7 | `CALCULATE([Units], ALLNOBLANKROW(Prod[Cat]))`, then with `ALLNOBLANKROW(Prod[Id])` | every sale, `Prod[Cat]` having a blank of its own; the sales without a product left out | left out in both |
| 8 | `MINX(T, IF(T[Id] = 1, T[Whole], T[Amount])) / 7`, `MINX` finding the whole number 1; `AVERAGEX(T, 0.1)` over three rows, compared with 0.1 | 0.142857; not equal | 0.1429, as the `IF` is an amount; equal |
| 9 | `FORMAT(DATE(2025, 3, 1), "Short Date", c)` and `FORMAT(-1234567.25, "#,0.00", c)` for `c` of ar-EG, ar-AE, ar-JO, ar-DZ and ar-TN | `1/3/2025` and CLDR's separators | two digits, as the three countries asked |
| 10 | `SUMX(T, IF(T[Id] = 1, T[Amount], T[Whole]))`, the whole numbers adding up past 922 337 203 685 477 | the figure, with a note that it is past what Power BI holds ([G820](#g820-a-product-whose-total-is-past-a-currency-2026-12-25-closed-2026-12-28) does the same of a product) | an error, or one gone round |

- **Answered by Power BI Desktop 2.161.851.0 on 2026-12-29**, BIcraft at a46560462. 1 to 5, 7 and the rest of 8 are as ours (in 2 the text is that of midnight, `3/2/2025`, and the table writes 23:59:59; 8, `AVERAGEX` is not equal to 0.1). To correct:

| | Desktop | Ours |
|---|---|---|
| 6 | an error, "division by zero", for the value and inside `ISBLANK` | a blank, and TRUE |
| 8 | 0.1429: `MINX` of an `IF` with an amount in one branch is an amount | 0.142857 |
| 9 | dates `01/03/2025` for ar-EG, ar-AE, ar-JO and `01-03-2025` for ar-DZ, ar-TN; numbers `-1,234,567.25` for the five | `1/3/2025` three times, `01/03/2025` twice; the numbers are the same |
| 10 | -844674407370954.1616: gone round, without an error | 1000000000000001, which is right; to be left, with its note |

- **How.** `xtask/src/desktop_session/questions.rs` holds the session's questions and is where these go.
- **Closed 2026-12-29**, branch `claude/the-rest-as-desktop`. 6, 8 and 9 are followed by the plan by blocks and both evaluators ([the rules](../formats/dax-functions.md#deviations-of-one-row), [the dates](../formats/locales.md#arabic-and-hebrew-2026-12-24)); Algeria and Tunisia have their own names of months, currency and separators, where they had those of Saudi Arabia. 10 keeps the right figure and its note.
  The questions are `rest` in `tests/documented/desktop.json`, seen failing, and `asked_since` compares random ones of the kind.
- **Effort.** S. **Priority.** P3: fractions of a second, amounts past 225 billion and halves on the fifteenth digit are rare in a report.

### G1007. Where a window stands when the filters of another table hide the cell's value (2026-12-28, closed 2026-12-29)

- **What.** A table `P` of `n` 1, 2, 3 and `g` 1, 2, 1, related to `G[g]`: `EVALUATE SUMMARIZECOLUMNS(P[n], TREATAS({1}, G[g]), "one", 1, "next", CALCULATE(COUNTROWS(P), OFFSET(1, ALL(P[n]), ORDERBY(P[n]))))`. The filter on `G` leaves the groups alone, so there is a cell for 2, whose row the filter hides.
  Ours, by both evaluators: no current row there, so `next` is blank. The other reading: the group's column is the outer one and "its value is used" ([Learn, OFFSET](https://learn.microsoft.com/dax/offset-function-dax)), so the row after 2 is 3 and `next` is 1. The cells 1 and 3 are blank by both. `INDEX` is not concerned, `WINDOW` with a relative bound is.
- **Found** by the judge of [G1006](../gaps-open.md#g1006-answers-judged-by-engines-that-share-nothing-with-ours-2026-12-28), which asks no such question since.
- **Answered by Power BI Desktop 2.161.851.0 on 2026-12-29**: `next` is **1** in the cell of 2, ours is blank. It is the other reading: the value of the group's column is used, though the filter on `G` hides its row.
- **Closed 2026-12-29**, branch `claude/the-rest-as-desktop`. The current value of a column is the one that the filters on the column itself leave, in the plan by blocks (`own_values`) and in both evaluators (`own_code`); the evaluators no longer list the cells that have rows to know it. `window-where-the-row-is-hidden` of `tests/documented/desktop.json`, seen failing.
- **Priority.** P3: it takes a snowflake, a filter on its far table and a measure that has a value without rows.

### G1081. Object-level security: the questions for Desktop (2026-12-29, closed 2026-12-29)

- **What.** The public pages do not settle these; ours hides, or takes the page at its word, meanwhile. Desktop has no editor of object-level security: the roles are written in its TMDL view, then View as.
- **Model.** `Product` (`Key`, `Name`, `Rank`, `Cost`): 1 Bike 2 4, 2 Car 1 300. `Sales` (`Key`, `Qty`): 1 10, 1 5, 2 7. `Sales[Key]` to `Product[Key]`, many to one; `Product[Name]` sorted by `Product[Rank]`. Roles: `NoCost` (`Product[Cost]` none), `NoProduct` (`Product` none), `NoKey` (`Product[Key]` none), `NoRank` (`Product[Rank]` none), `Both` (`NoCost`, and `Sales[Qty] > 5`).

  | Roles | Question | Ours | The other reading |
  |---|---|---|---|
  | `NoCost` and `NoProduct` | `EVALUATE ROW("v", MAX(Product[Cost]))` | the column is not found | 300: a role grants what it does not name |
  | `NoCost` | `EVALUATE Product` | two rows of `Key`, `Name`, `Rank` | an error |
  | `NoCost` | `DEFINE COLUMN Product[Cost] = 1 EVALUATE ROW("v", MAX(Product[Cost]))` | 1 | an error, and what it says |
  | `NoKey` | `EVALUATE SUMMARIZECOLUMNS(Product[Name], "v", SUM(Sales[Qty]))` | Bike 15, Car 7 | an error |
  | `NoRank` | a slicer of `Product[Name]` | Bike, Car | Car, Bike: the order is told, or an error |
  | `NoCost` and `Both` | `EVALUATE ROW("v", COUNTROWS(Sales))` | refused, in either order | 3: the roles that secure objects hide the same |

- **Answered by Power BI Desktop 2.161.851.0 on 2026-12-29**. 1 (the column is not found), 2, 4 and 5 are as ours; 5 was seen in View as itself (Bike, Car under `NoRank`; Car, Bike without a role). One is not:
  - **3**, a hidden column defined again: Desktop refuses, "Le nom de colonne [Cost] a déjà été utilisé dans la table 'Product'"; ours 1. A name that is taken stays taken, though the message then tells that the column exists.
  - **6, nothing to correct**: `NoCost` with `Both` is refused by View as itself, whatever the objects the two hide: "La combinaison de rôles sélectionnée n'est pas prise en charge, car la sécurité [au niveau de] l'objet ne peut pas être combinée à partir de rôles différents" (words in brackets cut in our picture). As ours. Asked through a connection that names both roles, the local engine gives 3, in either order; readers do not come that way.
- **Closed 2026-12-29**, branch `claude/the-rest-as-desktop`. 3 is refused in the words that a name taken has, by every way of evaluating (`open_column` in `dax_query.rs`; `a_query_may_take_the_name_of_a_hidden_object`, seen failing). The words tell that the column exists, and nothing more, as Desktop's do. A measure or a table of a hidden object's name, not asked, is defined as before.
- **Effort.** S. **Priority.** P2: before a release that changes object-level security again.
- **Done (2026-12-29, branch `claude/allselected-as-desktop`)**: where no value of the column is seen, the one that a filter on it leaves is the current one (`outer_value` in `preview_eval_window.rs`, `hidden_groups` in `preview_eval_batch_window.rs`). Asked in `tests/documented/desktop.json`, on `linked.bim`, seen failing in the three ways before.

### G1170. Three drawings add up a measure that does not add up (2026-12-29, closed 2026-12-29)

- **What.** **Wrong figure**, seen beside Power BI Desktop 2.161.851.0 on synthetic data. The engine's answers are right
  (`dax.evaluate` gives Desktop's); the drawing adds up the rows of a visual to get a value of a wider group, which is right only
  for measures that add up. `Products Sold` is a `DISTINCTCOUNT`:

  | Visual | Question | Ours | Desktop |
  |---|---|---|---|
  | combo chart, stacked or clustered, with a legend | columns `Amount` by `Channel`, line `Products Sold`, by quarter | 41, 41, 37, 40 | 16, 16, 15, 16 |
  | the same | line `Average Sale` (`AVERAGEX`) | about 1.6K, 1.1K, 0.9K, 1.8K | 533.70, 359.19, 362.05, 603.70 |
  | the same | line `Bike Part`, a percentage | 78.0 %, 69.1 %, 65 %, 79.4 % | 79.6 %, 65.0 %, 81.6 %, 79.8 % |
  | donut under the Fluent 2 theme | the number in the hole, `Products Sold` by `Channel` | 47 | 16 |
  | waterfall with a breakdown | the columns, `Products Sold` by year, broken down by `Channel` | 47 and 46 | 16 and 16 |

- **Whom it meets.** The first is an ordinary chart (sales by channel in columns, margin % as the line), also in small multiples. A
  percentage is the worst: the simple mean of the legend's rows looks plausible. The two others need a distinct count, an average or a
  ratio. The same code is in 0.15.2 (read, not run).
- **Where.** `crates/render/src/data.rs`, the `Y2` columns beside a legend (`add_to`, then a division by the number of rows for a
  percentage; the line's error bars as well); `donut_total` in `parts.rs`; the columns of the breakdown in `charts.rs`. The HTML
  viewer's page has its own copy of each (`crates/view/src/page.html`).
- **To do.** Ask the engine for the value without the legend, the category or the breakdown, as Desktop does: its query for the combo
  chart groups the line by the axis alone and joins it to the columns. A test of each with a `DISTINCTCOUNT`, and of the line's error bars.
- **As Desktop's.** The total column of a waterfall without a breakdown is the sum of its steps there too (47); shares of a donut and of
  a 100 % chart are shares of that sum; stacked columns, ribbon, funnel, treemap, scatter, two levels of an axis and KPI.
- **Priority.** P1.
- **Closed 2026-12-29**, branch `claude/drawings-that-add-up-016`. Each of the three has the engine's value, asked without the legend, the slices or the breakdown under the filters of the visual
  (`crates/engine/src/preview_wider.rs`; [render.md](render.md#values-of-a-wider-group-than-the-rows)), in the renderer and the viewer's page, small multiples, error bars, windows of a scrolled chart, visual calculations and "Show value as" too.
  One question more, none where the rows add up. Tests: `crates/engine/tests/report/wider_tests.rs` compares what both draw with the engine asked directly, for a sum, a distinct count, an average and a percentage under six kinds of filter; `preview_wider_tests.rs`. What is left is
  [G1180](../gaps-open.md#g1180-drawings-that-add-up-rows-where-desktops-answer-is-not-known-2026-12-29).

### G1184. A table that both versions refuse is refused ten to fifty times later than in 0.15.2, at each change (2026-12-29, closed 2026-12-30)

- **What.** Found when the four files of [since-0-15-2.md](../releases/since-0-15-2.md) were made and timed again on the code of 0.16.0 (541b3380). The table `Readings[Moment]`, `Sensor[Sensor]` (500), `Readings[Pressure]` (nearly all different) and a measure changed from `AVERAGE(Readings[Temperature])` to `AVERAGE(Readings[Temperature]) + 1`.
  The constant gives a value to every crossing of a sensor and a reading, so there are millions of rows, and both versions refuse the table. 0.15.2 says so at once ("more than 20000 combinations"), 0.16.0 after 5 s on 1 million rows and 7 to 9 s more than 0.15.2 on 10 million ("more than 5000000 combinations").
- **What it costs.** The refusal is not kept: each edit of the model, save and refresh waits for it again, a measure that no visual reads too (6 s on 1 million rows, for 0.08). A page or a slicer that does not reach the table does not wait.
- **Smallest question.** By `bicraft-cli mcp --view`, seconds until every visual has its answer, once each:

  | The measure becomes | 1 million rows, 0.15.2 | 0.16.0 | 10 million, 0.15.2 | 0.16.0 |
  |---|--:|--:|--:|--:|
  | `AVERAGE(…) + 1` | 0.09, refused | 5.3, refused | 1.6, refused | 10, refused |
  | `AVERAGE(…) * 1.1` | 0.44 | 0.35 | 3.6 | 0.80 |
  | `AVERAGEX(Readings, … + 1)` | 0.52 | 0.43 | 3.9 | 0.77 |

- **Not known.** Whether the code before [G1176](../gaps-open.md#g1176-long-tables-that-0160-refused-and-0152-shows-what-is-left-2026-12-29) was as slow (not built); where the time goes (no profile). To look at first: whether the measure has a value without rows is known before any of them is read (`of_own_rows`, `preview_eval_first.rs`), and `CANDIDATES_CAP` could be compared with the counts of the columns then.
- **Harness.** `oracles/gestures/make.py` and `session.py`.
- **Effort.** S to M (estimated). **Priority.** P2: no table is lost, but every edit of such a report waits.
- **Closed 2026-12-30**, branch `claude/refused-at-once-016`. By a profile, 5.8 of 6.3 s of processor time were in `Walk::blocks`: the first rows were looked for in the visual's order, and all the rows of the readings were read again for each sensor of each moment, one pressure found each time, until the work limit.
  - **Told first.** The combinations there surely are, by the numbers of values that the columns already have, before any row is read, where no filter reaches the tables (`surely_crossed`, `preview_eval_leading_shown.rs`). Then whether the first 1,024 rows surely take more readings than a visual may have, from the rows of the first values in the visual's order and the members they are crossed with (`walk_is_too_long`).
    Neither is a guess: a table is refused so only where its listing would have been.
  - **An edit pays nothing twice**: no refusal is late enough to be kept. With forty forms on 10 million rows, the longest takes 0.5 s, under a filter.
  - **Measured**, 0.15.2 and the branch by turns, three times, the wait after the measure changed:

    | Moment, sensor and pressure, but where said | 1 million rows, 0.15.2 | Before | Now | 10 million, 0.15.2 | Now |
    |---|--:|--:|--:|--:|--:|
    | `+ 1`, `IF(ISBLANK(…), 0, …)`, `COALESCE`, `FORMAT`, a text, a rank, `SUM(…) + 0` | 0.04, refused | 4.9 to 6.7, refused | 0.01, refused | 1.0 to 1.1, refused | 0.03 to 0.08, refused |
    | A constant alone | 0.34, the pairs with a reading | 5.3, refused | 0.01, refused | 1.6, refused | 0.03, refused |
    | `+ 1`, from the greatest or the least value | 0.05, refused | 0.12, refused | 0.00, refused | 1.2 to 1.3, refused | 0.01, refused |
    | `+ 1`, by pressure or by sensor first | 0.05, refused | 0.20 to 0.26 | 0.05 | 1.3, refused | 0.08 to 0.11 |
    | The columns of the readings together; two columns; by date | 0.01 to 0.04, refused | 0.09 to 0.27 | 0.04 to 0.05 | 0.02 to 1.1, refused | 0.07 to 0.10 |
    | Four columns, the site last; five | 0.04, refused | 5.0 to 6.7, refused | 0.01, refused | 0.05 to 1.1, refused | 0.03, refused |
    | One site of twenty | 0.17 | 0.57 | 0.15 | 1.3, refused | 0.17, refused |
    | One sensor; one day; few pressures | 0.02 to 0.10 | 0.03 to 0.16 | 0.01 to 0.11 | 0.09 to 0.76 | 0.07 to 0.61 |
    | All sites but one; all days but a month; 100 sensors by a top N | 0.06 to 0.10, refused | 5.2 to 7.5, refused | 0.03 to 0.06, refused | 1.4 to 2.5, refused | 0.36 to 0.46, refused |
    | Filtered by the measure itself | 0.05, refused | 0.08, refused | 0.00, refused | 1.2, refused | 0.00, refused |
    | Items with no data, a plain average | 0.67 | 1.3 to 1.6 | 0.60 | 2.7, refused | 0.15, refused |

    "Before" was timed once, beside a build: its short times are too long. Every table shown before is shown, with the same rows. The whole session of Readings: 1 million rows 5.2 s in 0.15.2, 3.5 now; 10 million 50 and 26.
  - **0.15.2 showed one that is refused**: a constant alone, 1 million rows. It listed the pairs that have a reading, though it crosses the members where they are few (1,500 of 1,500, but 57 of 85,500 past its limit). The refusal is right.
  - **Three faults of the lot itself**, never merged, found by the drawn tables: with a table without rows the crossing is empty, and shown; telling was charged to the work of the visual, which then lacked it; a few moments of three readings were enough to tell nothing.
  - Tests: `a_crossing_too_large_is_refused_before_its_rows_are_read` (by counts of listings and readings), `a_crossing_with_a_table_without_rows_is_not_refused`, `no_table_is_refused_that_its_rows_would_show` (drawn tables with and without what is told first, under roles, filters, any order and any limit).
  - What is left: [G1190](../gaps-open.md#g1190-a-table-with-a-row-for-every-combination-what-is-left-2026-12-30).

### G1085. An agent on stdio that cancels a question waits for its end all the same (2026-12-29, closed 2026-12-29)

- **What.** `bicraft-cli mcp` reads its next line once it has answered the one before, so `notifications/cancelled` is read when the question is over, and is ignored (`Server::notification`, `serve_with_limit` in `crates/mcp/src/lib.rs`). Seen: a question of 5 to 7 s cancelled after 0.5, 1.5 and 2.5 s; the next one, `EVALUATE ROW("n", 1 + 1)`, is answered 2 to 5 s later, when the first ends.
  Its own time limit (`timeout_ms`, 30 s by default) is the only thing that stops it.
- **Not so elsewhere.** On a server a closed connection stops the question, and an edit that waits for the session is answered 7 to 58 ms later ([G1011](#g1011-a-time-limit-is-looked-at-between-two-operators-2026-12-28-closed-2026-12-28)).
- **To do.** A thread that reads the lines, and raises the cancel flag of the call named (`Session::execute_with_cancel`) as `serve` does; the answer to a call that was cancelled is not sent, as the protocol asks. S (estimated).
- **Priority.** P2: an agent that changes its mind waits, 30 s at most unless it asked for more.
- **Closed 2026-12-29, branch `claude/stopped-and-said`.** The messages are read while a call runs (`crates/mcp/src/stdio.rs`): a cancellation stops it, `ping` is answered at once, the progress is told, and the end of the input stops a question ([mcp.md](mcp.md#cancelling-ping-and-progress)).
  What it does not stop is in [G1103](../gaps-open.md#g1103-what-a-cancellation-does-not-stop-2026-12-29).

### G1117. The width of a column follows rows a role hides (2026-12-29, closed 2026-12-29)

- **What.** Found by the judge of [G1080](../gaps-open.md#g1080-every-way-a-reader-is-told-something-judged-with-a-twin-2026-12-29) (`ways.py`, seed 111601, model 0, the reader held to `'Store'[Area] = USERPRINCIPALNAME()`): the PDF of the report has two table visuals whose first column is 8.4 px narrower or wider when only hidden rows differ (147.45 and 139.07 px). No value is told; the width of one that is hidden is.
- **Where it comes from.** Not of DirectQuery: the same over the tables imported (`--ways view`). Not looked further: which measure of a column's texts the width is taken from (`crates/render/src/tables.rs`, or the format the engine gives).
- **To do.** Take the width from the rows the roles keep; the page and the pictures too, if they do the same.
- **Effort.** S. **Priority.** P2.
- **Closed on 2026-12-29 (branch `claude/groups-under-a-role`): the width is that of the text shown, whose capitals are the model's.** The same seed made again: every row of the reader reads `CLOSED` in one file and `Closed` in the other. An imported column keeps one spelling
  of the texts that differ by case alone, that of the first row that holds one, as a model stores it; in the twin, that row was hidden and had another text. The judge puts what it compares in lower case, so that only the width of the drawing told the two apart.
  - Nothing is laid out from a hidden row: the renderer is given the rows that the roles keep and no other. Test: `a_table_is_as_wide_as_the_texts_its_reader_sees` (`crates/engine/src/export_pdf_tests.rs`), which asks also that the pictures differ without the role. No code was changed for it, so it was not seen failing.
  - What a reader may gather is that some row, theirs or not, writes the word in capitals. The spelling is in the stored column and the others are not, in a file saved by Desktop too: BIcraft cannot give it back. Over DirectQuery the spelling is that of a row the role keeps.
  - The judge's twin keeps the text of a hidden row that spells a word for the others (`oracles/judge-outside/ways.py`, `twin`), but over DirectQuery.

### G1045. A record or a list made for each row (2026-12-28, closed 2026-12-28)

- **What.** `each [Net = …, Tax = …]`, `each try …`, `each {…, …}` and `Table.TransformRows` made a record or a list as a value for each row, which the step after, most often an expand, took apart again: 1.2 GB or more for 2 million rows of three fields (estimated from 5 million).
- **Closed 2026-12-28, branch `claude/power-query-row-by-row`.** The workers write a column for each field (`crates/data/src/m/fields.rs`, [data-sources.md](../formats/data-sources.md#steps-by-blocks)); a function without a compiled form whose first row gives a record has its records
  taken apart too. Figures in [benchmarks-log.md](benchmarks-log.md#row-functions-lookups-and-records-2026-12-28). Test, against the row evaluator: `row_functions_over_drawn_tables_are_the_evaluators`.
- **Left**, in [G1044](../gaps-open.md#g1044-row-functions-what-is-still-computed-a-row-at-a-time-2026-12-28): a `try` that fails on most rows.

### G1258. A question stopped while it is the first to read an imported column loses that column (2026-12-30)

- **What.** After an import, before any save, a question that reaches its time limit while it numbers a column nobody had read leaves the column without its rows: each later question that reads it is refused, "a column could not be stored", until the table is loaded again. The other columns answer.
  Seen from `bicraft-cli mcp` on 10 million rows (`Sales[Amount]`, a decimal column of some 5 million values), a rank for each of a million members stopped after 200, 300, 400 or 700 ms: `[Net]` is refused from then on, on 1 and 4 threads. Stopped after 60 ms or 1 s, nothing is lost.
  The code of 0.16.2 without G1094 (`day-0162` at bdf5e5b1) does the same. A `.pbix` saved afterwards has the column whole: `[Net]` is right once it is opened.
- **Why**, as the code reads. `WaitingColumn::numbered` (`preview_store_waiting.rs`) lets go of the kept rows (`*held() = None`) before `finish_loose(run)` has made the column; a stop there leaves neither. Not followed further.
- **Left.** The rows put back, or let go of only once the column is made; a test that stops the first question at any moment and asks again. A stop by the reader's cancellation, not tried, goes by the same `run`. S.
- **Priority.** P1.
- **Closed 2026-12-30**: a column is made whole once its kept rows are let go of (`WaitingColumn::numbered`, `pool::unstopped`), in 0.16.1. Test: `a_question_stopped_while_it_numbers_a_column_leaves_it_whole`.

### G1257. `ALLSELECTED` of a table under a filter on columns of several tables, where nothing is iterated (2026-12-30)

- **What.** A wrong figure, of the plan by blocks: in `EVALUATE ROW("a", CALCULATE(CALCULATE([Amt], ALLSELECTED(Prod)), FILTER(CROSSJOIN(VALUES(Prod[Id]), VALUES(Sales[Qty])), MOD(Prod[Id] + Sales[Qty], 2) = 0)))` the pairs kept are lost, and every pair of a product kept and a quantity kept is counted.
  Found by the random questions of G1094 (`filters_on_pairs_answer_as_the_general_evaluator`, seed 153716266, model 6, query 13: 6,402.9 for 2,933.5). The code of 0.16.2 without G1094 (`day-0162` at bdf5e5b1) gives the same wrong figure.
- **Why**, as the code reads. Where no filter is of a group or of a row iterated, the evaluator leaves the filters as they are (`Engine::modifier`, `stays`). The plan (`Run::filtered_by`, over `Calc::selected`) takes away those on the columns named, then puts back those `ALLSELECTED` goes back to on the same columns:
  a filter on pairs is cut in two, one for each side. `Run::is_all_written` tells the case, and is asked for groupings only.
- **Left.** To pass over `selected` where `is_all_written` holds, for one row and for several; then the values of `pairs` that name `ALLSELECTED`, left out of its questions today, are drawn again. S.
- **Priority.** P2.
- **Closed 2026-12-30**: where every filter was written, `ALLSELECTED` takes nothing away in the plan either (`Run::taken_back`), in 0.16.1. Test: `what_is_selected_keeps_a_filter_on_pairs_where_nothing_is_iterated`; the values of `pairs` that name `ALLSELECTED` are drawn again.

### G1262. After an undo and a redo, a query of the model is in another place (2026-12-30)

- **What.** `undo_gives_back_what_was_there_and_redo_the_changed_one` (`crates/engine/tests/commands/undo_tests.rs`) fails on one of its 56 sequences, each time: case 41, seed 1, start 4 (a PBIX), saved after each step: `visual.exclude`, then `expression.remove {"name": "Staging", "force": true}`, both undone, then the first done again.
  After the first query of the list, the others are then `RangeStart`, `RangeEnd`, `Staging`, where they were `Staging`, `RangeStart`, `RangeEnd`. None is lost and none differs; the order is what the Queries pane and the file show.
- **Found.** By the tests of G1261, on `day-0162` at 0a939c1a without that lot too: not of it, not corrected there. The sequences are drawn from the list of commands, which the lots of 0.16.2 made longer: this one may be new to the test, and the fault older. Not looked for on an earlier tree.
- **Want.** The order it had. The steps of the undo keep it (`history.rs` holds whole models), so what a save and an undo do between them to a PBIX's queries is where to look.
- **Priority.** P3, but the test is red until then. **Effort.** S (estimated).
- **Closed 2026-12-30**: one fault, seen twice: a save numbered an object given back after all the others. An undo past a save of a PBIX gives it back in its place (`crates/metadata/src/former.rs`, G696). Test: `a_pbix_gives_back_an_object_in_its_place`; case 41 of the undo test passes.

### G1255. Redo after a query was removed puts the list of queries back another way (2026-12-30)

- **What.** `undo_gives_back_what_was_there_and_redo_the_changed_one` (`crates/engine/tests/commands/undo_tests.rs`) fails on one of its 56 sequences: case 41 (seed 1, start 4, saved after each step), `visual.exclude`, then `expression.remove` of the query `Staging`, then undo and redo of the first. The model's expressions are not those of before: where one side has
  `RangeStart`, the other has `Staging`, and those after it are one place off.
- **Found.** By the tests of the lot `keys-made-in-the-question-016`. The same case fails on `day-0162` at bdf5e5b1 alone: not of that lot, not corrected there. The other 52 tests of the program pass.
- **Not known.** Whether a user can see it (a removed query that comes back at a redo) or only the comparison of the test; whether 0.16.1 has it.
- **Where.** The undo of `expression.remove` beside a step of the report, with a save between them.
- **Priority.** P2 until it is known: it would be a change of the user's model that nobody asked for. S (estimated).
- **Closed 2026-12-30**: one fault, seen twice: a save numbered an object given back after all the others. An undo past a save of a PBIX gives it back in its place (`crates/metadata/src/former.rs`, G696). Test: `a_pbix_gives_back_an_object_in_its_place`; case 41 of the undo test passes.

### G1167. The bench runs engines together on memory that a container does not give (2026-12-29, closed 2026-12-29)

- **What.** `cargo xtask open-bench set` decides from the machine's memory whether the engines fit together (`fits` in `xtask/src/open_bench/whole.rs`). In a container limited to 13.4 GB on a machine of 16, a model that did not fit was asked of all of them at once: the system ended the process of one, whose question then counted as not answered, and later the bench itself, without a result for the model it was at.
- **Closed 2026-12-29**, branch `claude/public-bench`. The memory is the least of the machine's and of the limits of the process's control group and those around it, in both versions of Linux's control groups (`memory_mb`, `limit_files`). `the_limit_of_a_container_is_looked_for_in_every_group_around`, seen failing without the groups around. The two models it touched were measured again: one goes engine by engine now, and no process of the rounds was ended.
- **Priority.** P3: a development tool.

### G980. Groups by several columns that nearly every row has alone: what is left (2026-12-28, closed 2026-12-29)

- **Done** (branch `claude/pairs-first`, [storage-engine.md](storage-engine.md#groups-counted-while-they-are-told-apart-cratesscansrcfirstsrs-2026-12-28-g980), [batch-evaluation.md](batch-evaluation.md#pages-and-lists)). It is what G953 of `claude/column-facts` opened.
  An id and a number were told apart by sorting the rows, listed by a second scan and a second sort, counted by a third pass, then each looked up. The rows are dealt once by a hash; a group is counted, or added up, as it is met, and a `TOPN` makes the first ones alone.
  Synthetic tables of seeds drawn after the build, 4 threads (1 thread), milliseconds, before → after:

  | Question | 1 M rows | 10 M rows |
  |---|---:|---:|
  | the 100 best ids and numbers by their rows | 136 → 18 (307 → 39) | 1,906 → 98 (6,363 → 342) |
  | the same by a sum | 145 → 16 (338 → 36) | 1,770 → 117 (6,957 → 532) |
  | id, date and kind, some dates blank | 137 → 15 (347 → 34) | 2,097 → 103 (5,797 → 322) |
  | how many ids and numbers together | 47 → 7 (95 → 17) | 1,515 → 51 (6,529 → 234) |
  | the largest count among all of them | 131 → 41 (289 → 90) | 1,697 → 429 (6,724 → 1,511) |

  With the plan by blocks, off by default. With the evaluator users have, whose lists of groups share the numbering: the 100 best 2,036 → 584 ms at 10 M rows, by a sum 2,199 → 410. 337,000 real flights by day and number: 25 → 4 ms, 4 threads.
  The most memory held is 0.82 to 1.10 times that before at 1 M and 10 M rows, up to 1.18 on the flights (85 → 100 MB).
- **Left.**
  - **A question that needs every group** (`MAXX(SUMMARIZECOLUMNS(…), [a])`, a rank of each) still writes the list of them, their numbers and each value: 0.43 s for nearly 10 M groups, of which telling them apart is a third at most (0.1 s for 5 M by itself). Folding over the groups as they are met, with no list, is what would remove the rest. M (estimated).
  - **A filter that leaves few rows**: 25 → 5 ms at 10 M rows, 8 → 5 at 1 M (four threads). No step stands out in what remains: the values the filter keeps, the plan, the rows read. Not one of them looked at further.
  - Columns of a dimension in the grouping, a first value that is an expression, a least or a greatest: the cells are all made, as before. S to M.
  - Ties told apart by a column of more than 4,096 texts are all kept until the next step. S.
  - A table of the ids is still made where a filter leaves few rows and the column's ids are not known to be its values. S.
  - At 200,000 rows such a list asks for 1.1 to 1.4 times the bytes it did (`work_counts`), its rows being dealt to parts. S.
- **Not run**: Windows, macOS, 100 M rows, the real set of the weather, Power BI Desktop (no file it reads changes).
- **Effort.** Given at each point (estimated). **Priority.** P2.
- **Closed** on 2026-12-29 (branch `claude/groups-every-one`): every group in one reading, columns of a dimension, filters that leave few rows. What is left of it is [G1072](../gaps-open.md#g1072-questions-that-need-every-group-by-several-columns-what-is-left-2026-12-29).

### G656. A branch of another number type than its expression keeps its own (2026-12-24, closed 2026-12-29)

Found by the random comparison of G597.

- **What.** `COALESCE(T[c], 2)` or `IF(test, T[c], T[n])`, `T[c]` a Currency and `T[n]` a whole number, is a Currency by its
  expression; in a row where the whole number is taken, BIcraft's evaluators keep a whole number. An iterator over rows of
  both adds them as doubles, so a sum near the largest Currency may be an error on one path and a number on another
  (`SUMX(T, COALESCE(T[c], 2)) - 1`), and an average keeps digits past the fourth.
- **Smaller since 2026-12-24** (branch `claude/expressions-by-blocks`): an iterator adds amounts beside whole numbers in ten
  thousandths, on every path, so their sum has the same digits in any order. It is still a decimal number.
- **Smaller again since 2026-12-26** (branch `claude/wrong-answers-uncorrected`): `SUMX` and `AVERAGEX` of an expression that is a Currency by its type take the whole numbers
  among its values as Currency, on every path, so `(SUMX(U, COALESCE(U[c], 2)) - 1) / 7` is rounded as a Currency divided is, and an average has four decimals
  (`Engine::as_currency`, `Totals::value` on vectors, `stands_in` row by row; `a_whole_number_in_place_of_an_amount_is_one`, seen failing). The comparison of `preview_eval_errors_tests.rs` draws a `COALESCE` of the two again. **Left**: `MINX` and `MAXX`; one row alone (`COALESCE(T[c], 2) / 7`); an `IF` or a
  `SWITCH` of a Currency and a whole number, whose type is not told, still a decimal number.
- **`IF` and `SWITCH`: tried and taken back (2026-12-28, branch `claude/verdicts-on-plan`).** [The page of `IF`](https://learn.microsoft.com/dax/if-function-dax) settles it: results that are numbers of two types are converted to one. Told so in `static_type` (a Currency beside a whole number is a Currency), sums and averages came out as Currency in every way of evaluating, and two things broke:
  the averages that DirectQuery sends in its `GROUP BY` are not rounded so (six sources: 3.999966666666667 beside 4), and whole numbers past a Currency's range in one branch become an error where their sum was right (`whole_numbers_alone_in_a_cell_keep_their_digits_beside_amounts`). To do with the SQL of the sources in the same change, and the second seen in Desktop.
- **Where.** `iterate_agg` and `Engine::call` (`IF`, `SWITCH`, `COALESCE`) in `crates/engine/src/preview_eval.rs`, and
  `preview_eval_blocks.rs`; `eval_k` in `preview.rs` for the row-by-row evaluator.
- **How.** Convert the value taken to the type of the expression where that is a Currency, on every path at once; then let
  the comparison of `preview_eval_errors_tests.rs` mix the types of its branches again.
- **To see in Desktop.** The value of such an average.
- **Asked of Power BI Desktop 2.161.851.0 (2026-12-28, [the session](../dev/desktop-session.md#done-on-2026-12-28)).** The average is **0.357100**, a fixed decimal number, where BIcraft gives 0.357143: the `IF` of an amount and a whole number is an amount. **To correct.**
- **Corrected 2026-12-28, branch `claude/desktop-values`.** The `IF` or `SWITCH` of an amount and a whole number is an amount by its type (`branch_type`, `is_amount` in `preview_eval_tables.rs`), so that `SUMX` and `AVERAGEX` of it
  are, by both engines and on every path: 0.3571. `a_branch_beside_an_amount_is_one`, seen failing. **Left**: a whole number that is itself past an amount is still added up as a whole number; `MINX` and `MAXX`; and the value of one row (`IF(…, 1, [Amount]) / 7` is 0.142857 where the rule gives 0.1429). Each of the evaluators picks a branch in its own place, six of
  them, and none knows its type there; in the plan by blocks it is one conversion in `Planner::call`, to be made once it answers alone, with that of [G943](#g943-an-average-of-amounts-and-whole-numbers-together-is-rounded-or-not-by-how-it-is-read-2026-12-28-closed-2026-12-28).
- **Met on 2026-12-29** (branch `claude/faults-left-016`, drawn, `BICRAFT_FUZZ_SEED=1229716`, 120 cases of `folds_answer_as_the_general_evaluator`; the same before that branch): the branch computed as a column, then averaged by its name.
  `AVERAGEX(ADDCOLUMNS(VALUES(Team[Tag]), "x", IF(ISBLANK(Team[Tag]), 3, CALCULATE(SUM(Sales[Amount])) + 2)), [x])` is 87.50715 by the plan by blocks, 87.5072 by the general evaluator and by the rule above: the type of a column that a query makes with an `IF` is lost. Not corrected. S.
- **Closed 2026-12-29, branch `claude/one-type-per-expression`.** The plan by blocks tells the type of `IF`, `SWITCH`, `COALESCE`, `IFERROR`, `DIVIDE` with an alternate and `SELECTEDVALUE` when the question is prepared, by one function (`given_type`), and turns each
  result into it where it is chosen (`Planner::of_one_type`); under calculation items that change a measure's type, for each item. `MINX`, `MAXX`, variables, measures and items follow, as their expression is typed already. Visual calculations and the grouped queries of
  DirectQuery have the same rule. [The rules, and where each comes from](../formats/dax-functions.md#one-type-for-an-expression).
  - Three faults found on the way: a text held by a variable counted as a decimal number; `ISINT64` and `ISDOUBLE` of an `IF` of two number types were an error; an average of an `IF` of an amount and a decimal number was rounded in the groups whose rows all took the amount.
  - The store, asked for an iterator as it is written, gives its results the same type on its arrays (`Op::As`), and `MINX` and `MAXX` look for their value on arrays too: no question is slower, and those that choose between two number types take less than half the time in all.
  - The old evaluator is not changed. The random comparisons with it accept a difference when the plan, each result left its own type, has the evaluator's answer to the digit (`only_by_type`, `own_types`).
  - Tests, seen failing: `a_value_has_the_type_of_its_expression_whichever_is_taken` (each pair of six types in nine forms), `a_figure_is_rounded_by_the_type_of_its_expression`, `a_calculation_item_gives_one_type_too`, `a_visual_and_a_query_show_one_type`,
    `random_choices_have_the_type_of_the_rules` (against a reading of the rules that shares nothing with the engine).
- **Left**, for Desktop: [G1056](../gaps-open.md#g1056-the-type-of-coalesce-divide-and-lookupvalue-of-two-number-types-2026-12-28).

### G1289. A short answer without `ORDER BY` comes in another order when memory is short (2026-12-30, closed 2026-12-30)

- **What.** `EVALUATE SUMMARIZECOLUMNS(Cat[Rank], TREATAS({"Zz", "ab"}, Prod[Name]), "v0", [Aims])` gave its two rows, the rank 0 and the blank, the blank first where a step of the question had found no room for a moment, beside other readers; the values were right.
  Found by `random_models_answer_alike_at_every_limit`, seed 1276608001, on GitHub's Linux runner, before the lot that corrected it.
- **Why.** DAX promises no order without `ORDER BY`, but a short answer (4,096 rows at most, `IN_ORDER`) has one here: the combinations of each table by their first row, its blank member last. Groups that do not fit together are made by ranges of the codes of a column (`preview_eval_batch_regions.rs`) and were
  put one after the other as these come: the blank has the first code, and under a filter the codes are not in the order of the rows seen. The first rows of `TOPN` lost the order of its keys too.
- **Closed.** `Run::in_the_order_of_the_whole` puts the rows of a short answer made by parts in the order of the whole; those of `TOPN` are ranked again. One look at the tables of the grouping, only where parts were made, ended once every combination is met.
- **Tests**, each seen failing without it: `a_short_answer_has_one_order_whichever_step_has_no_room` (each reservation of a question refused in turn: this very question, eight times), `a_short_answer_made_by_parts_has_the_order_of_the_whole`.
- **Left.** Rows of `SUMMARIZE` and `DISTINCT` of a filtered table made by parts keep the order of the parts; [G1290](../gaps-open.md#g1290-a-grouping-by-columns-of-several-tables-has-two-orders-without-order-by-2026-12-30) for groupings read at once.

### G12. Thin PBIX not yet opened against a published model (M3.2) (closed 2026-12-31)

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
- **Closed on 2026-12-31.** Decided by the maintainers on 2026-12-31: the decision of 2026-11-24 stands, a
  thin report over a published model is not pursued. The limit is said in
  [limits.md](limits.md#left-out-on-purpose) and [pbit.md](../formats/pbit.md).

### G62. Analyze insights on a data point (2026-11-18, closed 2026-12-31)

- **What.** "Explain the increase / decrease" and "Find where the distribution is different" on
  a data point. Whether Desktop 2.159 still offers them was not re-read.
- **Done (2026-11-27, branch `feat/g62-analyze`).** `visual.analyze {page, visual, point, kind?,
  fields?, top?}` (`crates/engine/src/visual_analyze.rs`, [analyze-point.md](../analyze-point.md)):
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
  [analyze-point.md](../analyze-point.md): `visual.analyze` takes `measure` (the measure analyzed),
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
  whether it bins or pairs the same way). `visual.explain_anomaly` keeps columns only. A date axis in the
  added visual's filter is tested since 2026-12-23
  (`the_added_visual_filters_a_date_axis_to_its_two_points`): it already worked.
- **Effort.** S for what is left (needs Desktop).
- **Closed on 2026-12-31.** Decided by the maintainers on 2026-12-31: the analysis is announced as BIcraft's
  own, with its own rule, and is not compared with Desktop's: no answer of Desktop would make it wrong.
  [analyze-point.md](../analyze-point.md) says so.

### G100. Excel Power Pivot import left (2026-11-20, closed 2026-12-31)

- **Done.** [formats/powerpivot.md](../formats/powerpivot.md) (M11.33): `file.open` of an `.xlsx` /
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
- **Closed on 2026-12-31.** Decided by the maintainers on 2026-12-31: the import of a Power Pivot workbook is
  kept and not developed further. What it does not read (connections, culture, perspectives) is said in
  [powerpivot.md](../formats/powerpivot.md#mapping-to-the-power-bi-model).

### G132. File view and app chrome (2026-12-02, closed 2026-12-31)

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
  BIcraft does not have, so a tool would get the file). Shared files, cloud folders and SharePoint stay
  out of scope (closed services).
- **Effort.** S.
- **Closed on 2026-12-31.** Decided by the maintainers on 2026-12-31: BIcraft starts no external tool, as DAX
  Studio and Tabular Editor expect Desktop's engine and could only be given the file
  ([limits.md](limits.md#left-out-on-purpose)); recommended files on the start page are look and workflow, no
  goal.

### G148. Model documentation export (2026-12-03, closed 2026-12-31)

- **Status.** Open, mostly done 2026-12-03. Asked by the maintainers: a data dictionary of the
  open model, as community documentation generators give, in BIcraft's own words.
- **Done (2026-12-03).** `model.document` (File › Export › Document the model, the command
  palette, CLI `bicraft-cli run` and MCP `run_command`; [mcp.md](../agents/mcp.md) "Model documentation")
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
- **Done (2026-12-23).** `reports` lists the usage of other reports bound to the model too, as
  `model.usage` takes them, each usage naming its file; the app's Add another report… offers it where
  it can pick a file (not in the browser). Tests: `the_usage_in_other_reports_is_listed_too`
  (engine), `document_the_model_runs_model_document` (UI).
- **Dropped.** Row counts for a model without stored data: nothing in the file gives them, so
  `unknown` stays.
- **Left.** The workbook opens in LibreOffice (2026-12-23, the Retail template, every sheet converted
  to PDF); it has not been opened in Excel.
- **Effort.** S.
- **Closed on 2026-12-31.** The workbooks of a model document were opened in Excel for Windows on 2026-12-29,
  among the twenty-three of [G1106](../gaps-open.md#g1106-the-files-bicraft-writes-opened-by-other-programs-2026-12-29):
  twenty-one open without a word of repair, and the two refused, about number formats, are corrected. What
  Excel has not said yet (the values of the cells) is in that entry.

### G235. Running totals and the constant part of a filter (2026-12-22, closed 2026-12-31)

- **Gap.** The constant part of a `FILTER` condition (`MAX(Date)` in a running total) is evaluated on every row: 6–12 s by day, about 0.1 s once.
- **Evidence.** Finding 3 of the [engine review of December 2026](design-engine-review-2026-12.md): its workload, load, places in the code and risks. BIcraft's own numbers.
- **Want.** The change that finding describes, with results identical to today's (last digits of doubles only where the review says so), checked against the general path.
- **Done (2026-12-22).** The parts of a `FILTER` condition that read no row are evaluated once, when first reached, and comparisons over a whole table use the columns' sorted values (`ALL('Date'[Date])` by day: 203–230 ms, 4.7–5.5 s before).
- **Done (2026-12-22, second step).** Running totals over `ALL('Date')` and `ALLSELECTED('Date')` share one scan after 16 different filters (0.12–0.18 s by day, 5.5–5.8 s without it).
- **Done (2026-12-23).** A column of an outer row has one value per cell, variables of the condition
  that read no row are evaluated before it, and `RELATED` in a condition over the fact goes by
  blocks: 0.6–8.2 s → 0.2–0.7 s over 10 M rows, same answers
  ([benchmarks-log.md](benchmarks-log.md#conditions-with-variables-outer-rows-and-related-2026-12-23)).
- **Done (2026-12-23, second step).** `CALCULATE(…, ALLSELECTED('Date'))` in a condition is evaluated once
  when its filter arguments remove every filter a row makes, and a variable that is a column of the
  row, no text, no longer keeps the others evaluated per row: by day over 2 M rows, 6.3 s → 0.20 s for such a variable, refused past 9 s → 0.21 s for
  `ALLSELECTED`
  ([benchmarks-log.md](benchmarks-log.md#tables-iterated-in-the-cells-2026-12-23)).
- **Done (2026-12-23, G442).** `EARLIER` in a condition is read once and stands as a variable, and
  `ISAFTER` and `ISONORAFTER` in a condition place each value of a column once and evaluate no row.
- **Done (2026-12-23, third step).** A running distinct count or median is the last cell's, changed
  by the days that differ (`preview_eval_running.rs`;
  [storage-engine.md](storage-engine.md#running-distinct-counts-and-medians-preview_eval_runningrs-2026-12-23-g235)):
  by day over 2 M rows, 2.49 s → 0.17 s for the customers so far, refused past 9 s → 0.22 s for a
  median. A computed or text variable that reads the row no longer keeps the others evaluated per
  row, and an outer row's column in a condition over several columns of the fact takes the path of
  G239
  ([benchmarks-log.md](benchmarks-log.md#conditions-made-of-measures-functions-by-blocks-and-running-distinct-counts-2026-12-23)).
- **Left.** Other `ALLSELECTED` parts are still evaluated per row; a running standard deviation or
  variance keeps one scan per cell, as adding in another order would change its last digits (1,827 days
  over 2 M rows: refused → 7.14 s).
- **Effort.** S.
- **Closed on 2026-12-31.** Both points are done: a running deviation adds up exact sums and sums of squares
  from one scan ([storage-engine.md](storage-engine.md), *Groups add up*), and `ALLSELECTED` in a `FILTER` is
  one filter for all the cells, with the condition beside it ([batch-evaluation.md](batch-evaluation.md)).

### G239. A filter over the fact table (2026-12-22, closed 2026-12-31)

- **Gap.** `FILTER` over the fact table as a filter argument became a list of rows, hashed for each cell (1.9–6.1 s where the column form takes 0.04–0.10 s).
- **Evidence.** Finding 7 of the [engine review of December 2026](design-engine-review-2026-12.md): its workload, load, places in the code and risks. BIcraft's own numbers.
- **Done (2026-12-23).** The filter keeps the filters that select the rows instead of the rows
  (`crates/engine/src/preview_eval_factrows.rs`; [storage-engine.md](storage-engine.md#filters-over-the-fact-table-preview_eval_factrowsrs-2026-12-23-g239)):
  by month over 10 M rows, 8.5–9.0 s → 0.04–0.06 s, same answers
  ([benchmarks-log.md](benchmarks-log.md#filters-over-the-fact-table-2026-12-23)).
- **Done (2026-12-23, second step).** A measure or `CALCULATE` of the row in the condition, several
  columns with a value of the filter context, `||` on every thread, a table variable, and a table
  at the one side of a relationship take the path too (`preview_eval_rowmeasure.rs`,
  `preview_eval_blocks.rs`; [storage-engine.md](storage-engine.md#filters-over-the-fact-table-preview_eval_factrowsrs-2026-12-23-g239)):
  by month over 10 M rows, 0.9–11.1 s → 0.04–0.21 s, and 0.36 s for a measure, which stopped at the
  time allowed before, same answers.
- **Done (2026-12-23, third step).** Conditions made of measures: a `CALCULATE` that leaves the row
  some of its filters (`CALCULATE([Sales], ALLEXCEPT(Sales, Sales[Customer])) > 1000`) has one value
  per customer, computed for all at once (`preview_eval_keyed.rs`); a `VAR` and an iterator over the
  table are read in the row (`preview_eval_rowmeasure.rs`). A condition with a value of the cell
  (`Sales[Amount] > AVERAGE(Sales[Amount])`, a variable of the measure) is one pass for every cell,
  whatever its columns (`preview_eval_cellrows.rs`), and `COUNTROWS` and `SUMX` of such a `FILTER`
  no longer list the rows
  ([storage-engine.md](storage-engine.md#filters-over-the-fact-table-preview_eval_factrowsrs-2026-12-23-g239)).
  Over 2 M rows, by month: refused past 9 s → 0.28 s for the customers' total, 2.75 s → 0.06 s for a
  variable, 0.69 s → 0.04 s for a product of columns against a value of each month; by day, refused
  → 0.03 s for the average and 0.05 s for last year's sales as that value, same answers
  ([benchmarks-log.md](benchmarks-log.md#conditions-made-of-measures-functions-by-blocks-and-running-distinct-counts-2026-12-23)).
- **Done (2026-12-24, fourth step, branch `claude/iterations-shared`).** A condition that holds a list
  (`Sales[Status] IN {"a", "b"}`, `f(T[c]) IN D`), a function of a column of up to 4,194,304 values, and conditions the
  second of which fails without the first ([G643](#g643-a-measure-for-each-row-of-a-large-table-2026-12-24-closed-2026-12-31)).
- **Left.** Evaluated once per cell or row by row still: a measure of the row beside a value of the
  cell (60 cells over 2 M rows: 0.74 s → 0.76 s), one that sees every column of the row but one or
  two, one whose filter arguments read data or use `ALLSELECTED`, and a condition of the kind above
  when what is evaluated over the rows also reads another table; a total by several columns of very
  many combinations (2 M customers by 50 stores over 10 M rows, refused past 30 s before and after);
  a table with a blank row under `ALL`; a table that reaches a dimension by two ways. Finding the
  rows equal to others takes about 0.3 s at 10 M rows, once until the data change or the cache is
  cleared.
- **Effort.** S to M each.
- **Closed on 2026-12-31.** A measure of the row beside a value of the cell and a total by millions of pairs
  are one pass since ([batch-evaluation.md](batch-evaluation.md#rows-as-filters)). What the plan by blocks
  still asks a cell at a time, `ALLSELECTED` on some of the columns and filters that the cell changes over
  several tables among it, is in [G923](../gaps-open.md#g923-what-the-plan-by-blocks-asks-a-row-at-a-time-2026-12-27), which
  said it too.

### G833. What the added forms of questions showed of the engine (2026-12-26, closed 2026-12-31)

- **What.** Seen by the bench of [G832](../gaps-open.md#g832-the-bench-asks-the-forms-of-questions-it-lacked-and-opens-each-file-cold-what-is-left-2026-12-26), not corrected: it changed no engine code. Measured on seed 760894, 10 M rows,
  4 threads, engine of f7123b4ce; the share outside the store is the trace's (`dax.evaluate`, `detail`). The causes are read from the trace, not from a profile.
  - **Opening a file reads all of it**: 626 MB from the disk for a card of `captures`, 2,354 MB for one of `wide`, whatever the question. Taken up in
    [G852](../gaps-open.md#g852-a-file-opened-cold-what-is-left-2026-12-26) on 2026-12-26: sooner, and read whole by default still.
  - **`RANK` with `PARTITIONBY` over the pairs of two columns** (the three best of each group): 28 s on `staff`, past 30 s on `calls`, `members`, `meters` and `survey`; past 30 s already at 100,000 rows on a model of seed 5.
    The sums are the store's, 99 to 100 % of the time is after them.
  - (Done, [G848](gaps-done.md#g848-a-column-made-of-one-or-two-others-then-grouped-filtered-or-counted-2026-12-26-closed-2026-12-31).) **A text transformed, or a moment cut, row by row, then `GROUPBY`**: 5 to 8 s for `LEFT` or `HOUR` over 10 M rows, 23 s for a piece between two marks (`SEARCH`, `MID`), 7 s for `UPPER`, past 30 s on the names of `captures`. All
    the rows go to the evaluator.
  - **An average beside each row of its group** (`SUMX(VALUES(k), VAR m = CALCULATE(AVERAGE(x)) RETURN CALCULATE(SUM(x), KEEPFILTERS(x > m)))`): two requests to the store for each member on `staff` (1,973 members, 14 s) and `gauges`; refused on
    `orders` for its memory (5.1 GB held, 484,318 groups); 0.2 to 1.9 s elsewhere. 8.5 s at 100,000 rows on `stock` of seed 5.
  - **Smaller**: members of a large dimension without a row (`FILTER` of the table, `ISBLANK` of a count) 1.1 s on `members`.
- **Done (2026-12-26): a page deep in a list, and the rows of one identifier.** [storage-engine.md](storage-engine.md), "Lists of rows".
  - **A page** written as `TOPN` of a `TOPN` the other way round, `TOPNSKIP` or `WINDOW` between two absolute positions is found by its rank in the
    scan, its other columns read for its rows alone. On the drawn `events` and `claims` at 10 M rows (4 threads, the general way before): 6.1 and 7.3 s before for rows 10,001 to 10,100,
    20 and 27 ms after; 25 and 135 ms at row 5,000,000, up to 0.5 s where 9.5 million rows are blank in the first key and long texts tell them apart; 1.9 and 2.1 GB held before,
    0.5 and 0.6 after.
  - **One identifier or a few**, by `=`, `==`, `IN` or `TREATAS`: no table as long as the column is made. The rows of a text identifier of `claims`: 0.15 to 0.26 s before, 2 ms after; of a number of `events`: 36 ms and 6.
  - What is left of the two: the forms of a page that are not recognised (listed in storage-engine.md), `ORDER BY` of an identifier with tens of thousands
    of rows, whose sort is most of its time, and the app's own table ([G850](#g850-the-apps-table-visual-over-more-rows-than-are-kept-whole-what-is-left-2026-12-26-closed-2026-12-31)).
- **Done (2026-12-26, branch `claude/ranks-within-groups`,
  [storage-engine.md](storage-engine.md#ranks-within-groups-preview_eval_arrangedrs-preview_eval_amongrs-2026-12-26-g833-g846)).** The ranks, the rows beside a value of their group and the members
  without a row. The relation of a window function is sorted once for the rows that see the same; the limits of every group are computed, then one pass keeps the rows within those of their
  own; the keys a fact holds are marked by one scan. Six models of a seed drawn after the build (459516), 10 M rows, 4 threads, the 17 questions of these three forms, sum of medians: 69.3 s, two of them stopped at 30 s, → 0.56 s; six others of a seed drawn after the last change (602679), 18 questions: 80.6 s, two stopped, → 0.57; on one thread, eleven of them, 13.4 (one stopped at 8) → 0.97.
  On real weather records (9 M rows): the ranks from past 20 s to 20 to 31 ms, a measure that ranks in each cell to 0.8 s, rows above their station's average 367 → 23 ms, stations without rain 26 → 9 ms. The 736 questions of the seventeen
  models at 1 M rows have the same answers before and after; the eleven that a first pass had slower are level when asked again by turns.
- **Left.** Nothing of its own: every point has been taken up, and what is left of each is said in
  [G846](gaps-done.md#g846-ranks-and-members-written-in-ways-the-engine-does-not-recognise-2026-12-26-closed-2026-12-31) (ranks and members), [G848](gaps-done.md#g848-a-column-made-of-one-or-two-others-then-grouped-filtered-or-counted-2026-12-26-closed-2026-12-31) (texts and moments),
  [G850](gaps-done.md#g850-the-apps-table-visual-over-more-rows-than-are-kept-whole-what-is-left-2026-12-26-closed-2026-12-31) (pages) and [G852](../gaps-open.md#g852-a-file-opened-cold-what-is-left-2026-12-26) (opening). To be closed by the maintainers once the lots are merged.
- **Where.** `crates/engine/src/preview*.rs`; `crates/pbix` for the opening (by their names, not from a profile).
- **Effort.** M each (estimated). **Priority.** P1: some everyday questions are stopped.
- **Closed on 2026-12-31.** Done: every point was taken up, and what is left of each is in [G846](gaps-done.md#g846-ranks-and-members-written-in-ways-the-engine-does-not-recognise-2026-12-26-closed-2026-12-31), [G848](gaps-done.md#g848-a-column-made-of-one-or-two-others-then-grouped-filtered-or-counted-2026-12-26-closed-2026-12-31),
  [G846](#g846-ranks-and-members-written-in-ways-the-engine-does-not-recognise-2026-12-26-closed-2026-12-31) (ranks and members), [G848](gaps-done.md#g848-a-column-made-of-one-or-two-others-then-grouped-filtered-or-counted-2026-12-26-closed-2026-12-31) (texts and moments),
  [G850](gaps-done.md#g850-the-apps-table-visual-over-more-rows-than-are-kept-whole-what-is-left-2026-12-26-closed-2026-12-31) (pages) and [G852](../gaps-open.md#g852-a-file-opened-cold-what-is-left-2026-12-26) (opening). To be closed by the maintainers once the lots are merged.
- **Where.** `crates/engine/src/preview*.rs`; `crates/pbix` for the opening (by their names, not from a profile).
- **Effort.** M each (estimated). **Priority.** P1: some everyday questions are stopped.
- **Closed on 2026-12-31.** Done: every point was taken up, and what is left of each is in [G846](#g846-ranks-and-members-written-in-ways-the-engine-does-not-recognise-2026-12-26-closed-2026-12-31), [G848](gaps-done.md#g848-a-column-made-of-one-or-two-others-then-grouped-filtered-or-counted-2026-12-26-closed-2026-12-31),
  [G850](gaps-done.md#g850-the-apps-table-visual-over-more-rows-than-are-kept-whole-what-is-left-2026-12-26-closed-2026-12-31) and [G852](../gaps-open.md#g852-a-file-opened-cold-what-is-left-2026-12-26). The lots are merged.
  [G846](gaps-done.md#g846-ranks-and-members-written-in-ways-the-engine-does-not-recognise-2026-12-26-closed-2026-12-31) (ranks and members), [G848](gaps-done.md#g848-a-column-made-of-one-or-two-others-then-grouped-filtered-or-counted-2026-12-26-closed-2026-12-31) (texts and moments),
  [G850](#g850-the-apps-table-visual-over-more-rows-than-are-kept-whole-what-is-left-2026-12-26-closed-2026-12-31) (pages) and [G852](../gaps-open.md#g852-a-file-opened-cold-what-is-left-2026-12-26) (opening). To be closed by the maintainers once the lots are merged.
- **Where.** `crates/engine/src/preview*.rs`; `crates/pbix` for the opening (by their names, not from a profile).
- **Effort.** M each (estimated). **Priority.** P1: some everyday questions are stopped.
- **Closed on 2026-12-31.** Done: every point was taken up, and what is left of each is in [G846](gaps-done.md#g846-ranks-and-members-written-in-ways-the-engine-does-not-recognise-2026-12-26-closed-2026-12-31), [G848](gaps-done.md#g848-a-column-made-of-one-or-two-others-then-grouped-filtered-or-counted-2026-12-26-closed-2026-12-31),
  [G850](#g850-the-apps-table-visual-over-more-rows-than-are-kept-whole-what-is-left-2026-12-26-closed-2026-12-31) and [G852](../gaps-open.md#g852-a-file-opened-cold-what-is-left-2026-12-26). The lots are merged.

### G1084. The open faults of priority 1 and 2, tried before 0.16.0 (2026-12-29, closed 2026-12-31)

- **What.** Every open gap of priority 1 or 2 whose first line says a figure is wrong or old, or a question refused, stopped or failed, taken by the lot `faults-left-016` on `lead-merge-1225c` at 2022a38c: tried where a question, a clock or a time limit settles it, on small data made for each. Those that hold a wrong figure or a stop are corrected or closed; this is what is left, for a decision.

  | Gap | Tried | Before | Now |
  |---|---|---|---|
  | [G1033](gaps-done.md#g1033-a-calculated-column-computed-in-the-session-keeps-the-day-it-was-computed-on-2026-12-28-closed-2026-12-29) | a column `FORMAT(TODAY(), …)` not saved, asked at three `as_of` and across two midnights | the first day, each time | the day asked for |
  | [G1011](gaps-done.md#g1011-a-time-limit-is-looked-at-between-two-operators-2026-12-28-closed-2026-12-28) | questions over 9 million rows they make, told to stop at any moment | up to 2.2 s late (7 s at 25 million rows before `limits-held`) | 0.24 s late at most; a limit of 1 s ends at 1.01 s |
  | [G959](gaps-done.md#g959-two-figures-of-the-engine-as-it-is-that-a-page-shows-wrong-2026-12-28-closed-2026-12-29) | sales until the month's end by the weight of the store, one day chosen; a format under a top N | wrong in the evaluator | right, by every way of asking |
  | [G956](../gaps-open.md#g956-the-stored-verdicts-and-the-public-pages-asked-of-the-plan-by-blocks-what-is-left-2026-12-28) | `CALCULATE(LOOKUPVALUE(…), CROSSFILTER(…, Both))` by country | a product found in every country | found where it was sold |
  | [G1038](../gaps-open.md#g1038-a-second-reading-of-the-plan-by-blocks-what-it-found-and-what-is-left-2026-12-28) | 66 calculation groups; the least amount by `TOPN(1, …)`; 1 divided by 0 and by -0 | refused; 3 rows; right already | answered; 1 row; right |
  | [G1031](gaps-done.md#g1031-four-tests-of-the-engine-that-fail-since-three-lots-were-joined-2026-12-28-closed-2026-12-29) | its four tests | failed on 2026-12-28 | pass on Linux |
  | [G1039](gaps-done.md#g1039-allselected-inside-a-calculation-item-2026-12-28-closed-2026-12-29) | a share of the total chosen in a slicer | an error | the share, since `share-of-total-item` joined the same day |

- **To decide, in this order.**
  1. G1039, an everyday calculation item that gave an error on a page: decided and corrected the same day; what is asked of Desktop is in [G1062](../gaps-open.md#g1062-what-allselected-goes-back-to-when-it-is-another-calculation-item-2026-12-29).
  2. [G1003](../gaps-open.md#g1003-what-a-hundred-million-rows-show-of-the-plan-by-blocks-2026-12-28), the first rows of a table by three of its own columns at 100 million rows: tried at that size and answered in 2 to 3 s since 2026-12-29 (branch `claude/first-rows-016`).
  3. **[G643](#g643-a-measure-for-each-row-of-a-large-table-2026-12-24-closed-2026-12-31), P1, M.** One of 180 usual visuals is refused on the page at a million rows. Not tried again here.
  4. **[G956](../gaps-open.md#g956-the-stored-verdicts-and-the-public-pages-asked-of-the-plan-by-blocks-what-is-left-2026-12-28), P2, M.** The blank member between storage modes: told, not corrected.
  5. **[G850](#g850-the-apps-table-visual-over-more-rows-than-are-kept-whole-what-is-left-2026-12-26-closed-2026-12-31), P2, M.** A table visual stops at row 1,000,000 past 5,000,000 rows. It says so.
  6. **[G656](gaps-done.md#g656-a-branch-of-another-number-type-than-its-expression-keeps-its-own-2026-12-24-closed-2026-12-29), P3, S.** Tried: `IF(ISBLANK(T[c]), 2, T[c]) / 7` in the row where the 2 is taken is still 0.285714 for 0.2857; and an average of such a branch made as a column of the query keeps its fifth decimal (drawn: 87.50715 for 87.5072). Its other sums and averages are right. One conversion, once the plan answers alone.
  7. A chart whose time is over before its categories are sorted is sorted by its pieces and said nothing (met in G959): it says "Not sorted as asked" since 2026-12-29, with every other place of the kind
     ([what was cut short](drawing-limits.md#what-was-cut-short); what is left is in [G1102](gaps-done.md#g1102-what-was-cut-short-says-so-what-is-left-2026-12-29-closed-2026-12-31)).
- **Not tried, their entry or first line read**, as no question asked here settles them: G986, G942, G1053 and G571 (for Desktop), G10, G141, G482 and G1004 (a real source), G442 (functions refused by name, on purpose), G479 (saves refused in words), G161 and G164 (SQL refused by name), G618, G649, G951.
- **Priority.** P1 for what 3 says.
- **Closed on 2026-12-31.** Done: a record, whose seven points are closed or stand in their own entries ([G643](#g643-a-measure-for-each-row-of-a-large-table-2026-12-24-closed-2026-12-31),
  [G956](../gaps-open.md#g956-the-stored-verdicts-and-the-public-pages-asked-of-the-plan-by-blocks-what-is-left-2026-12-28), [G850](gaps-done.md#g850-the-apps-table-visual-over-more-rows-than-are-kept-whole-what-is-left-2026-12-26-closed-2026-12-31)).
- **Closed on 2026-12-31.** Done: a record, whose seven points are closed or stand in their own entries ([G643](gaps-done.md#g643-a-measure-for-each-row-of-a-large-table-2026-12-24-closed-2026-12-31),
  [G956](../gaps-open.md#g956-the-stored-verdicts-and-the-public-pages-asked-of-the-plan-by-blocks-what-is-left-2026-12-28), [G850](#g850-the-apps-table-visual-over-more-rows-than-are-kept-whole-what-is-left-2026-12-26-closed-2026-12-31)).

### G1242. Events on Power BI's own charts (2026-12-30, closed 2026-12-31)

- **What.** The same events over the native line, area and column charts.
- **Left out, and why.** Three ways were weighed on paper; none is written, rather than one that Power BI Desktop drops or that misleads.
  - Constant lines on the X axis hold their date and label in the report itself: an event that a role hides would be readable in the file, and no filter would apply to it.
  - One series more, with markers or error bars at the dates of the events, takes part in the value axis, the legend and the tooltip, and shows a figure that is none.
  - An annotation of BIcraft's own beside the chart would draw here and not in Desktop.
  - Meanwhile `visual.set_type` turns such a chart into a BIcraft Line / Area+, which shows them.
- **Left.** A Desktop session on error bars bound to measures, to see whether the axis, the legend and the tooltip can all stay clean. M.
- **Priority.** P3.
- **Closed on 2026-12-31.** Kept as it is (decided by the maintainers on 2026-12-31): no way of Power BI's own charts keeps the axis, the legend, the filters and the roles right, and the BIcraft Line / Area+ shows events. No Desktop session on error bars. Said in [visuals.md](../visuals.md#bicraft-line--area).

### G818. A name looked for in a large dimension is compared with each of its texts (2026-12-25, closed 2026-12-31)

- **What.** `CALCULATETABLE(Returns, Customer[Label] IN {"…", "…"})` over a dimension of 500,000 customers: about 6 of the 8 ms of the
  list are the comparison of the two names with every label (from a profile; 4 threads). The same for a filter on the names of any large dimension.
- **Done (2026-12-26, G833).** The texts asked for by `=`, `==` or `IN` are looked up in the index of the column's values once another question made it (a slicer,
  `TREATAS`); else, in a model in en-US, compared by their bytes with the texts as long as they, once the texts were read often enough to be written out.
- **Left.** Another language's comparison still reads each text while there is no index, and so do the first questions after a file is opened (0.2 to 0.4 s
  for 5 to 10 million texts, one run each).
- **Where.** `allowed` in `crates/engine/src/preview_eval_pred.rs`.
- **Effort.** S to M (estimated). **Priority.** P3.
- **Closed on 2026-12-31.** Same as [G1128](../gaps-open.md#g1128-the-first-question-of-a-column-does-not-make-all-of-it-ready-what-is-left-2026-12-29), point 4: the texts of a language with its own letters are still looked for by their keys. In en-US a name is found by its bytes, from the first question on.

### G272. A text of several scripts is not ordered as Power BI Desktop orders it (2026-12-23, closed 2026-12-31)

- **Gap.** BIcraft lays a text out from right to left when its first letter is Arabic or Hebrew
  ([render.md](render.md#text-written-from-right-to-left-2026-12-22)). Power BI Desktop 2.161.851.0 lays every text
  out as a left-to-right one: titles, cells, axis labels, slicer items, legends and text boxes
  ([formats/reading-direction.md](../formats/reading-direction.md#texts-of-several-scripts)). A text of one script is the same in both; one with
  numbers, Latin words or a final full stop has its parts in another order.
- **Evidence.** Synthetic reports of ours, 2026-12-23: «مبيعات 2026 (Sales) %50» starts with 2026 at the left in Desktop. BIcraft's rule is read from its
  code and note; the two drawings were not compared pixel by pixel.
- **Want.** A decision by the maintainers. Proposed: on a visual read from left to right, Desktop's order, so that a report looks the same
  in both; on one read from right to left, the first letter's, which readers of these languages expect.
- **Where.** `crates/render/src/bidi.rs`, `shape_line` in `crates/render/src/fonts.rs`, `reordered_line` in `crates/render/src/bodies.rs`.
- **Closed on 2026-12-31** (decided by the maintainers on 2026-12-31): on a visual read from left to right, every text is laid out from the left as
  Power BI Desktop does, titles, cells, axis labels, slicer items, legends and text boxes; on one read from right to left, by its first
  letter, which readers of these languages expect. `Canvas::set_unturned`, `bidi::in_unturned`; [render.md](render.md#text-written-from-right-to-left-2026-12-22).
  Tests: `a_text_of_two_scripts_is_laid_out_as_its_visual_reads`, `a_text_box_orders_its_words_across_styles_and_lines`. The HTML page (`--ui html`),
  removed in 0.17.0, keeps the first letter's order.

### G284. Sentences of the app that comment on BIcraft (2026-12-23, closed 2026-12-31)

The interface's rule is short words and no commentary: nothing on the translation's state, on the
technology or on how BIcraft compares. These sentences remain; none was removed, the choice is the
maintainers'. Read in `crates/ui/lang/template.json`; the module is in brackets.

- **Gap.**
  - On what BIcraft is or lacks: the reasons of Options' "Options BIcraft does not apply" ("BIcraft
    has no built-in assistant; AI agents work with it through bicraft-cli mcp.", "BIcraft has no
    features to switch on.", "BIcraft has no question box over the data.", "BIcraft sends no usage
    data.", "BIcraft does not update itself.", "BIcraft offers no default for the models it
    creates.", "BIcraft keeps its window preferences (theme, panes, saving) itself.", "BIcraft's Save
    As dialog asks for the folder each time.", "Power BI Desktop's own caches; BIcraft has none to
    manage here." (no longer true: it keeps a project's loaded tables, `model.forget_data`, G270), "these options concern Power BI Desktop's own components; BIcraft has no setting
    for them.") [`options_dialog`]; "BIcraft reads and edits the report but does not sign in to
    Power BI […] This is a known limitation, not pursued by the maintainers' decision." [`model_view`].
  - On how it compares: "BIcraft estimate: the expected range and the anomalies are computed by
    BIcraft, not by Power BI's algorithm." [`analytics_pane`]; "BIcraft and Power BI Desktop keep the
    table's data as it is." [`refresh_policy_dialog`]; "Power BI Desktop cannot switch an Import table
    back to DirectQuery (BIcraft can undo it)." [`storage_ui`]; "Saved with the model: Power BI Desktop
    then adds a column to a visual's values only through a measure; BIcraft's Build pane does not
    enforce it yet." [`options_dialog`]; "only PNG and SVG files can be used (the forms Power BI Desktop
    draws in a cell)" [`value_styles_dialog`]; "The query is the ODBC one Power BI Desktop runs
    with a SQLite ODBC driver installed." and DuckDB's, "Power BI Desktop's OAuth sign-in to Smartsheet
    is not available", "Without a server Power BI Desktop lists the account's datamarts", "The Basic
    columns are BIcraft's choice: Microsoft does not list them." [`get_data`].
  - On the technology: "BIcraft's own measurements of its own engine" [`query_detail`]; "BIcraft's own
    times, in milliseconds", "Evaluation (BIcraft)" [`perf_pane`]; "BIcraft's column-store requests and
    the rest of its evaluation" [`dax_query`]; "BIcraft logs in as you, through Windows (NTLM)."
    [`source_settings`]; "BIcraft journals each unsaved edit as it is made", "BIcraft journals the
    unsaved edits of every file" [`options_dialog`]; "Unsaved edits are journaled on this machine"
    [`recovery`]; "read by BIcraft without a driver" (three times), "read by BIcraft's own Oracle client
    without Oracle's software", "read through Athena's API by BIcraft's own client […] no ODBC driver
    is loaded", "BIcraft loads no ODBC driver: it reads through its own connector", the same for OLE DB,
    "which BIcraft runs and renews itself" (in some twenty sign-in notes) [`get_data`].
  - On what is not done: "Nothing is translated automatically." and "nothing is translated
    automatically" [`translations_dialog`]; "Settings BIcraft does not edit here; they are saved
    unchanged." [`analytics_pane`]; about forty notes of Get data end in what "is not supported"
    (Kerberos, OAuth, service principals…): useful where the person chooses a sign-in, long before it.
- **Want.** Each kept only where it helps the task at hand, shorter, or moved to the documentation.
- **Where.** `crates/ui/src/options_dialog.rs`, `get_data.rs` and the modules named above.
- **Effort.** S to M.
- **Closed on 2026-12-31** (decided by the maintainers on 2026-12-31: removed or shortened, but where they explain a choice on the screen). Some
  forty phrases went or were cut, in the seven languages: who runs and renews a sign-in, the driver Power BI Desktop would use, the
  reasons of the options that do not apply, the times of the Performance analyzer, the journal of unsaved edits, "Nothing is
  translated automatically", the thin report's "known limitation". Kept on purpose: "BIcraft estimate" on forecasts and anomalies, the sign-ins that
  are not possible, what stands in for an ODBC driver or an OLE DB provider, the settings saved and not applied.

### G1299. A save made just after ours can be taken for ours (2026-12-31, closed 2026-12-31)

- **What.** After a save, the session notes how its files are on the disk once the project was let go (`disk::wrote`, from `file_save`), and once the rows a refresh kept were written beside it. What another program saves in between is noted as this session's own:
  its next save goes over it without a word, which is what [several-programs.md](../several-programs.md) promises never to do.
- **Seen** by reading the code only, never in a run: the other program must open the file after our save and save within that moment, some milliseconds, longer where a refresh's rows are written. A program that waits for nobody (Git, a synchronising client) needs only to write then.
- **How.** The files noted while the save still holds them (`bicraft_pbip::save`, and the replacement of a PBIX or a `model.bim`), and a test with a pause between the two (`bicraft_env::pause`).
- **Effort.** S (estimated). **Priority.** P2: a save lost without a word, in a rare moment.
- **Closed 2026-12-31, branch `claude/nothing-lost`.** Made to happen each time by a pause put there by the test, for a project, a PBIX and a `model.bim`, after `file.save` and `file.save_as`: the next save went over the other program's. What is noted is now what was written:
  size, time and sum of each file before it takes its place (`crates/env/src/placed.rs`, `disk::wrote`), never what is found afterwards; a new project, the query tabs, a refresh of a PBIX and a save that wrote only some of its files are noted so too.
  - **Found on the way, and corrected.** The last look at a PBIX or a `model.bim` was taken before its bytes were waited for on the disk, seconds for a large file: it comes after, just before the renames, the backup made ready before it. Each file of a project is looked at once more before its own rename; one that changed meanwhile stays, and the others are put back, but for one another program has written over since.
    A file written again within one size and one time (a disk that counts in steps of two seconds, a client that gives files the time they have elsewhere, a clock put back) was not seen as another: a file whose time says too little, and any PBIX, are compared by what they hold too.
    The parts of a large PBIX left in its file were looked for, after its save, in whatever file was there by then: they are those of the file written, or an error (`FileSource::renamed`, `a_file_renamed_is_the_one_recorded`).
    Two programs that share no temporary folder (two containers on one volume, two users) took each other's staged files for those of a stopped save: on Linux and macOS each marks its own with a lock, and waits for the other's.
  - **Tests**, seen failing without it: `what_another_program_saves_just_after_a_save_is_not_taken_for_ours`, `what_another_program_saves_while_a_save_is_written_is_kept`, `a_file_changed_within_its_size_and_time_is_a_change`, `a_file_changed_while_it_is_replaced_is_kept_and_the_others_put_back`, `a_save_in_progress_is_left_to_who_shares_no_lock`, `a_file_being_written_is_left_to_who_shares_no_lock`, `writers_who_share_no_lock_never_mix`, `saves_that_share_no_lock_are_made_in_turn`, `two_programs_saving_one_project_never_lose_a_save` (processes with a temporary folder each),
    and `no_order_of_two_programs_and_git_loses_what_was_saved`: drawn orders of two programs and Git on one file, each program stopped at drawn steps (40 in the gate; 1,000 run here: 3,121 saves, 1,870 refusals, 1,572 stops, 917 files brought by Git).
  - **What stays.** Between the last look at a file and its rename a few microseconds are left, in which a program that waits for nobody can still save: no file system of the three gives a rename on a condition. With a PBIX's backup (`.bak`) that work is the backup's when it was written into the same file.

### G464. A Parquet load waits for ever if its receiver panics (2026-12-24, closed 2026-12-31)

- **Gap.** `fastparquet::load` (`crates/data/src/m/fastparquet.rs`) hands each row group to a function of its
  caller. If that function panics, the loop that frees the workers waiting in `Window::enter` is
  skipped, and the scope waits for them: the load never ends, where the panic should become an error
  (`Session::execute`). Seen with an assertion of a test that failed there. No function BIcraft passes
  today is known to panic.
- **Want.** The slots given back and `stop` set by a guard dropped on every way out, the return when a thread
  cannot be started included; a test whose receiver panics on a file of more row groups than workers,
  seen hanging first (with a time limit).
- **Found by.** G262, there before it.
- **Effort.** S. **Priority.** P3.
- **Closed 2026-12-31, branch `claude/nothing-lost`.** The threads are told that there is no work any more by a guard dropped on every way out of `parquetwork::each`, a receiver that panics included. `a_receiver_that_panics_ends_the_load`, seen waiting for ever (20 s) without it.

### G1051. A project whose table is renamed asks for a refresh when it is opened again (2026-12-28, closed 2026-12-31)

- **What.** A project refreshed by BIcraft keeps its rows when a column is renamed or removed or a formula changed, not when a table is: `table.rename`, `file.save`, then the file opened again says that the table's data are not available and names `data_root`. 0.15.2 does the same. Nothing is damaged: a refresh reads the rows again.
- **Why.** `entry_of` in `crates/engine/src/kept_rows.rs` finds the entry of the renamed table by its lineage tag, but the print of its query (`query_print`, through `table_fingerprint` in `refresh.rs`) has the table's name in it, so the two never agree.
- **Left.** Compare with the print under the name the rows were kept by. The fingerprint itself must stay: another one would have every project refreshed again after the change of version. S (estimated).
- **Priority.** P3.
- **Closed 2026-12-31, branch `claude/nothing-lost`.** The print is compared under the name the table had when its rows were kept (`kept_rows::columns_of`); the print itself is the same, so no project is refreshed again after the change of version. `a_renamed_table_keeps_its_rows_when_its_project_is_opened_again`, seen failing.

### G547. A click on a mark of many rows (2026-12-24, closed 2026-12-31)

- **Gap.** A mark that stands for many rows (an Other, a histogram's bin, a dense Scatter+ cell) selects at most the first
  1,000 of them in BIcraft, so what the rest of the page shows is of those. Its tooltip says so
  ("Selected by a click: First 1,000 of 3,000 rows"); the page's filter does not. In Power BI a histogram's bin
  gives 5,000 identities and a Scatter+ cell 1,000, without a word.
- **Want.** The selection held as a range or as a condition on the group, so that it is whole; or the same words in the
  packaged visuals' tooltips.
- **Where.** `crates/render/src/own_hits.rs`, `crates/engine/src/interact.rs`, `crates/engine/src/bvis/histogram.ts`,
  `crates/engine/src/chart_pack/scatter.ts`.
- **Effort.** M. **Priority.** P3.
- **Closed (2026-12-31, branch `claude/true-figures-visuals`).** A mark of more than 200 rows sends which rows of the visual it stands for, one bit a row (under
  8 KB for 30,000, where a server takes 64), with a sum of what they hold (`crates/render/src/row_set.rs`); the engine reads the points from
  the rows the reader sees and refuses the set when they changed ("click its mark again") (`interact_points.rs`). A selection holds 100,000 points and
  finds them by their keys; one too many is refused, no longer dropped. The page's filter, Ctrl, Include, Exclude, Group data, the report-page tooltip and
  See records take them all. A day of the Calendar that several moments give is chosen with all of them (the first alone before).
  In the packaged visuals a bin (5,000 before), a cell of the Scatter+ and a place of the Map (1,000) give every row they stand for.
- **Tests**, `crates/engine/tests/report/many_rows_tests.rs`: `a_click_filters_by_every_row_of_the_mark` (9,000 rows: the bins clicked one after the other give each row once),
  `records_and_exclusions_take_every_row_of_the_mark`, `a_mark_drawn_before_a_change_is_refused`, `a_day_has_all_its_hours_and_a_mark_its_measure`.
- **Left.** Power BI Desktop with thousands of selection ids: [G1327](../gaps-open.md#g1327-a-click-on-a-mark-of-thousands-of-rows-in-power-bi-to-be-seen-in-desktop-2026-12-31).

### G855. A Changed Type step over a database: what is still evaluated whole (2026-12-26, closed 2026-12-31)

- **What.** `Table.TransformColumnTypes` over a table of a database was not streamed: each cell became a value of M, the table was held whole, then converted. Whoever wants a fixed
  decimal from a database writes that step: a `numeric` arrives as a decimal number.
- **Done (2026-12-26, branch `claude/load-from-postgresql`,
  [data-sources.md](../formats/data-sources.md#postgresql), *A type step at the end of the query*).** A query that ends with that step, over a table a connector navigates to with its columns and rows chosen, is
  streamed for every connector: each chunk's values are converted by the step's own conversion; blanks, and numbers of at most four decimals that become a fixed decimal, are written into their column as
  they arrive (`typed` in `crates/data/src/m/fastremote.rs`, `Stepped` in `crates/data/src/m/wire.rs`). Three million rows of nine columns from a local PostgreSQL, one column to a fixed decimal: 4.1 to 4.7 s before,
  0.8 s after (one run of each, 4 cores). Test: `a_type_step_over_a_table_is_streamed_and_loads_as_the_general_path` (each of thirteen types to eight others, two cultures, against the evaluator).
- **Closed (2026-12-31, branch `claude/refresh-streamed`).** The rows of a connector's table go through every step its source does not take, as they come: after a type step or before it, over a grouping or a join the source makes, a sort and a group
  included, in a project's refresh too, which loads as a `.pbix` does. The source is asked the same questions as before ([data-sources.md](../formats/data-sources.md#tables-read-in-pieces)). Test: `steps_the_source_does_not_take_are_streamed`, thirteen queries of a scripted source, their rows, types,
  errors and requests against the evaluator's, seen failing before a query with a parameter was streamed. A preview asks the source for its first rows, so it has nothing to stream. Not tried on a real server.
- **Where.** `crates/data/src/m/{fastremote,wire,remote}.rs`.
- **Effort.** M (estimated). **Priority.** P3.

### G624. A redacted copy cannot be written into a server's workspace (2026-12-24, closed 2026-12-31)

- **What.** On `bicraft-cli serve`, `file.redact {out}` ends with "the redacted copy does not open again: server
  mode: `path` must be a path relative to the workspace root", and the copy is deleted. The viewer's Redact a
  copy, which gives the file as a download, is not concerned.
- **Why.** The check of the copy opens it by the absolute path already resolved, in a private session that takes
  relative paths only (`check`, `crates/engine/src/redact.rs`). Seen on 2026-12-24 with a project, while every
  long command was tried against the time of a call (G568); read in the code, not corrected in that lot.
- **Left.** Open the copy by its path from the root (`file.convert` hands its paths over unresolved), with a test
  in server mode for a project, a PBIX and a `model.bim`.
- **Effort.** S.
- **Closed (2026-12-31, branch `claude/wrong-answers-around`).** The copy is opened again by the path as it was asked (`check`, `crates/engine/src/redact.rs`), so a server writes it into its workspace: a project, a PBIX and a `model.bim`.
  Test `a_server_writes_a_redacted_copy_into_its_workspace`, seen failing without the change.

### G1206. The report in words: what a table's drawing says and its words do not (2026-12-30, closed 2026-12-31)

- **What.** Seen while the figures of an embedded report were read from its words ([webui.md](webui.md#screen-readers)), in the three browsers:
  - The total under a table is drawn, and is in its PDF, but not in the words: a screen reader is never told it.
  - A row of a table is given as many data points of the same name as it has columns ("Kind: Retail, Total: 1004.750, …", five times).
  - A card drawn with a display unit (1.855K) has its whole figure in the words (1854.750). To leave as it is: the words say more.
- **To do.** The total's row at the end of the table's words, named; one data point a row. S (estimated).
- **Where.** `crates/render/src/words.rs`, `crates/ui/src/outline.rs`; `agree` in `apps/bicraft-cli/tests/browser_control/figures.rs` leaves the total out and
  says so.
- **Priority.** P3.
- **Closed (2026-12-31, branch `claude/wrong-answers-around`).** The totals a table or a matrix draws are in its words, with the names they are drawn with: a table's total row, a matrix's subtotals and grand total, "Not computed" where one is not there (`crates/render/src/words.rs`, `TextTable::totals`).
  The app's accessibility tree, the browser's table (`tfoot`) and BIcraft's own matrix have them. A row of a table is one data point, whatever its columns. The comparison with the pages' figures (`agree`, `apps/bicraft-cli/tests/browser_control/figures.rs`) reads the totals too. The card's whole figure is left, as said above.
  Tests, seen failing without the change: `the_totals_drawn_are_in_the_words`, `a_tables_total_is_said_and_its_rows_are_one_point_each`.

### G1239. One preview asks its web address or its database several times (2026-12-30, closed 2026-12-31)

- **What.** A preview evaluates its query again when the rows do not load as they are, and to find the step an error starts at. A Python or R script is started once since 2026-12-30 ([scripts.md](../formats/scripts.md#running)); a web call that succeeds is sent once (the connector keeps its answer). Not so:
  - **a web call that fails**: 4 requests for one `query.preview` of an address that answers 500;
  - **a database**: 3 statements for a table of PostgreSQL as it is, 6 when a column holds records, 12 when a step after the reading fails. Those counts hold the statements that read the catalogue.
- **Seen** on 2026-12-30 with a small web server and the tests' stand-in for PostgreSQL (`bicraft_postgres::fake`), requests counted. The other databases were not counted.
- **Why it is apart.** Each connector has its own answers: keeping a failure for the length of a command goes in the web client's cache, and rows of a database would be held in memory. A service that counts or bills its calls, or a query that writes (`Value.NativeQuery`), feels it.
- **To do.** Keep a failed web answer for the length of the command; count which statements repeat, and keep the rows a preview read when they are few. M (estimated).
- **Where.** `evaluate_prepared` and `explain_within` in `crates/engine/src/query_preview.rs`; `follow` in `crates/webdata/src/http.rs`.
- **Priority.** P3.
- **Closed (2026-12-31, branch `claude/wrong-answers-around`).** What the first evaluation of a preview asked of a connector answers the others of the same command: a refusal, and the rows of a statement while they are few (`crates/data/src/replay.rs`, [how](../formats/data-sources.md#one-preview-one-request)). It stands before every connector, so for the databases that were not counted too.
  An address that answers 500 is asked once; a table of PostgreSQL, one with records and one whose later step fails send each statement once. Tests, seen failing without the change: `one_preview_sends_each_web_call_once`, `one_preview_sends_each_statement_once`, and those of `replay_tests.rs`.

### G622. A new report over no model, saved, does not reopen the same (2026-12-24, closed 2026-12-31)

- **What.** `undo_gives_back_what_was_there_and_redo_the_changed_one` (`crates/engine/tests/commands/undo_tests.rs`) fails on one of its 56
  sequences (case 16: seed 1, start 5, `report.new {}` then a save). The session's snapshot has no `model/data_state`; a new session over the saved
  file has an empty one (`"tables": []`, every other field null).
- **Found.** By the tests of G593, on the tree that lot starts from too (`lead-merge-1224b` merged in `next`): not of that lot, not corrected there.
- **Want.** One answer for both: no `data_state` for a model without tables, or an empty one while there is none.
- **Where.** `crates/engine/src/snapshot.rs` (`kept_data::model_data_state`), and what the test leaves out of the comparison.
- **Effort.** XS.
- **Closed (2026-12-31, branch `claude/wrong-answers-around`).** A model without a table has no `model/data_state`, in the session that made its report over a `model.bim`, once saved as a project and in a new session over it (`crates/engine/src/snapshot.rs`). Test `a_report_over_no_table_reopens_the_same`, seen failing without the change. The drawn sequences leave `data_state` out of what they compare since 2026-12-29, as a `model.bim` keeps no rows.

### G1102. What was cut short says so: what is left (2026-12-29, closed 2026-12-31)

- **What.** A visual whose answer lacks its order, its totals, a share, items, points of a sparkline, what its calculations read or a part of what a selection highlights, for want of time, rows or memory, says so under its drawing since 2026-12-29
  ([the table](drawing-limits.md#what-was-cut-short)). Found by refusing each question of 22 visuals in its turn, for want of time, of memory and of combinations.
- **Done (2026-12-29, lot `totals-never-invented`).**
  - A total that was not computed says "Not computed" in its place, in the renderer (the window, the browser app, pictures, PDF, print), in BIcraft's own matrix, in a Gantt's categories and in the page; the rows give it only where they add up to it
    ([the rule](drawing-limits.md#a-total-that-is-not-there)). A level of a matrix that is refused no longer takes the others with it.
  - The visuals that a single-select slicer filters say so when its first item cannot be found for want of time or memory; they showed every item.
  - A conditional title, background or border that was not computed is said under the visual.
  - Sparklines read 100,000 points for the visual, 1,000 before; one whose points were not all read is not drawn as if it had fewer.
  - A visual calculation that goes to a level that could not be read has no value; it was computed over what there was.
- **Left.**
  - BIcraft's badge "filters ignored" is also shown when items with no data could not be listed, beside the line that says it. S.
  - A refusal of a slicer's first item is kept as the other answers are, until the data change or the visuals are refreshed. S.
- **Priority.** P3: each case is rare.
- **Closed (2026-12-31, branch `claude/wrong-answers-around`).** The badge "filters ignored" is no longer beside items that could not be listed, which the line under the visual says (an assertion in `a_visual_whose_questions_are_refused_one_by_one_says_what_it_lacks`).
  A slicer's first item that was refused is asked again after 30 seconds, where it stayed refused until the data changed (`slicer_first_item`, `crates/engine/src/preview.rs`; test `a_first_item_that_was_refused_is_asked_again`, seen failing without the change).

### G1087. Four drawings seen wrong beside the empty ones (2026-12-29, closed 2026-12-31)

- **What.** Seen while looking at the pictures of [G1086](../gaps-open.md#g1086-no-visual-is-an-empty-box-without-a-word-what-is-left-2026-12-29); not corrected.
  - A pie or a donut of a thousand slices or more in the HTML viewer's page is covered by the lines of its labels, a dark shield; the renderer places the labels that have room.
  - A classic KPI of 120 x 80 px cuts its value on both sides: 253.46K reads "53.46". The fixed size was seen in Desktop at 200 x 165 px and more; what it does in a smaller one is to be seen there.
  - A Scatter+ of 10,000 points, 240 x 160 px: "10,000 points, density view" lies over the values of its horizontal axis.
  - A Venn diagram of thousands of sets writes "9992 more sets not drawn", without the separator of the other counts, and the names of its rows touch at 240 x 160 px.
- **To do.** S each (estimated), with a test of the text's place for the first three.
- **Priority.** P3.
- **Closed (2026-12-31, branch `claude/wrong-answers-around`).** The page drops as many labels of a pie as it takes, the smallest slices' first, where it stopped after a hundred (test `the_lines_of_a_pies_labels_do_not_cover_it_in_the_page`).
  A classic KPI narrower than 180 px, less than any seen in Power BI Desktop, makes its value small enough to be whole, in the renderer and the page (test `a_narrow_kpi_shows_its_whole_value`); at 200 px and more it overflows as Desktop's does.
  The sets left out of a Venn diagram are counted with their separators, and the names of its rows have the height of a row, in both drawers. The note of the Scatter+ was clear of the axis already: `small_scatters_and_venns_write_nothing_over_something_else` holds both. Each test but that point seen failing without the change.

### G873. What six new seeds find beside wrong answers of measures (2026-12-26, closed 2026-12-31)

Found by the random comparisons of G285 at 2,400 cases, on branch `claude/wrong-answers-measures`; the tree before it does the same in each.

- **Done (2026-12-28, branch `claude/direct-query-plan`).**
  - **Calculation items listed by name.** Not DirectQuery's order: the model drawn had a role whose own filter read more rows than `max_rows` allows. Which rows the role keeps was then not known, every column
    was refused, the group's Ordinal too, and a list of items, which reads no table, was shown all the same, out of its order. Such a visual is now refused with the reason, as every other is.
    Test `a_visual_is_refused_while_the_rows_the_roles_keep_are_not_known`.
  - **A blank category that is not there.** A condition on a table that stands between two others (products, between a stock and the categories) is no longer sent to its source where a value may show a blank row: the
    whole of that table is read, so the rows sent back are more than before for these visuals (a value everywhere, such as `1`, beside a filter on a middle table). Test `a_product_left_at_the_source_makes_no_blank_category`.
  - **A blank row lost across a relationship one to one**, found by the draws of this branch (seed 2061045), older than it: `COUNTROWS(VALUES(Info[Grade]))` over a table related one to one gave 3 for 4, the blank row that the
    rows without a match give it being told by none of the source's groups. The rows are read there. Test `a_blank_row_across_a_one_to_one_relationship_is_counted`.
  - **Two models a comparison did not end on.** They end on this tree, with either evaluator: 1 s for `user_defined_aggregations_answer_as_the_detail_table` with seed 1530077025, 11 s for `every_way_to_a_visuals_rows_gives_the_same_windows` with seed 3375008028.
    Which change did it was not looked for, and the draws may have changed since the seeds were noted.
- **A Currency result too large shown as nothing.** `((SUM(T[N]) / 922337203685478) * (MAX(T[C]) - 922337203685478))` by a group: DAX gives an error, a visual, by both of its evaluators, no row. `BICRAFT_FUZZ_SEED=79150203`,
  `BICRAFT_FUZZ_CASES=4800`, model 79150224 of `every_way_gives_the_same_error_for_the_same_cell`; found on 2026-12-26 on branch `claude/wrong-answers-uncorrected`, the same on the tree before it. S.
- **Left.** The last one. S. **Priority.** P3.
- **Closed (2026-12-31, branch `claude/wrong-answers-around`).** The last one has an answer since [G820](#g820-a-product-whose-total-is-past-a-currency-2026-12-25-closed-2026-12-28): the true amount, with the note that says that Power BI shows another, in the query and the visual. The seed draws other questions now, so the question itself was asked,
  with a product past the limit and one that is still refused (`* 1E30`), over a sum that is blank, 0, small or the largest and a Currency that is blank, 0, under 0 or the largest: the query by both evaluators and the visual, by its rows or not, agree in the forty-eight, the errors included.
  Test `a_currency_too_large_is_the_same_in_a_visual_and_a_query`; the code before this branch passes it as well, so it was not seen failing.

### G1267. A table whose values were reordered, made a BIcraft visual, has other columns once saved (2026-12-30, closed 2026-12-31)

- **Gap.** Found by the random undo test (case 196 of seed 20261231, a TMSL project saved after each step; the same on the code before the correction of G696). `visual.move_field` puts a table's second value first, then
  `visual.set_spec` makes it a drawing: the session lists the visual's columns as they were ordered, and a new session over the saved file in another order (`data/columns`: "Name", then "Sum of Qty", against the reverse).
- **Where.** Not traced: `visual.set_spec`, or the order of the roles a project's `visual.json` reads back.
- **Effort.** S (estimated). **Priority.** P3.
- **Closed (2026-12-31, branch `claude/wrong-answers-around`).** `visual.set_spec` gave the fields their roles without putting those of one role together, and a file lists them role by role: a table of a value, a column and another value, made a drawing, listed them in that order until it was opened again. They are put role by role at once (`role_by_role`, `crates/engine/src/visual_fields.rs`), as `visual.set_type` did.
  The same was so of a visual made one of BIcraft's (`visual.set_bicraft_visual`), of a new one whose fields are given out of their roles (`visual.add`) and of `report.apply`. Tests, seen failing without the change: `a_reordered_table_made_a_drawing_reads_back_in_its_order`, `fields_given_out_of_their_roles_read_back_in_the_same_order`. The 200 sequences of seed 20261231 pass.

### G1089. A question holds more memory than it reserves, on a program without a server's watch (2026-12-29, closed 2026-12-31)

- **What.** Measured question by question on Linux (a table of 400,000 rows, 400,000 different members; test build), beside what each reserved: 335 MiB taken for 36 reserved, under a limit of 64, by `ADDCOLUMNS(p, "r", COUNTX(FILTER(p, Sales[Tag] = EARLIER(Sales[Tag])), [a0]))`,
  `p` being the members with a number, and answered. Most questions stay near what they say. The answer is right and all is given back after it: nothing is kept.
- **Under a server's watch** (`Watch`, G961) the same question is refused at 256 MiB, the process having taken 354 for a moment, and under 64 MiB no question took more than 74. With four asked at once, 97 MiB under 64 and 107 under 256. So a server holds; a program with a limit that someone chose (`BICRAFT_MEMORY_LIMIT` for the desktop
  app and the command line) counts what is reserved alone.
- **To do.** Reserve what the join of a table with itself holds while it is made (the numbers of its keys, the pairs), as [G961](../gaps-open.md#g961-a-server-asked-by-several-takes-more-memory-than-its-limit-for-moments-what-is-left-2026-12-28) did for sorts and lists of combinations; or start the watch in every program that has a limit. S to M (estimated).
- **Where.** `crates/engine/src/preview_eval_batch_lasting_tests.rs` (`what_a_question_takes_is_what_it_reserved`, a tool), `crates/mem/src/lib.rs` (`Watch`).
- **Priority.** P3: a limit someone sets on their own computer, passed for the time of a question.
- **Closed 2026-12-31, branch `claude/memory-told-and-held`.** Both were done. The keys and the pairs of a join are reserved before they are made, and what the process really holds is looked at in every program that has a limit, not on a server alone (`bicraft_mem::follow_system`); what the window and the open model held before the first question takes no room of a limit someone chose.
  Seen before: 1.5 million rows joined with themselves under 83 and 92 MB ended the program in a cgroup of the margin of a pod, and 800,000 under 71 MB held 396 MB for 42 s. Now the same questions are refused in 1 to 3 s, in words, 214 MB held at most. Tests: `a_table_joined_with_itself_says_what_it_takes`, `a_limit_someone_chose_is_that_of_what_the_questions_hold`.

### G1154. The merges of the morning of 0.16.0 read against each other (2026-12-29, closed 2026-12-31)

- **What.** The merges of `lead-merge-1225c` that `review-joins-016-b` ([G1108](../gaps-open.md#g1108-the-last-lots-of-0160-read-against-each-other-2026-12-29)) had not seen, made again (`git show --remerge-diff`) and read against their two sides, by the lot `review-joins-016-c`: `stopped-and-said` (2b5b6800e), `past-memory-016` (53bd5baac), `slower-lines-016` (637990e25), `filters-never-dropped-016` (6ac45a433), `many-readers-016` (b5e048807), with `small-machine-plan` (d4a8948f9) and `review-joins-016` (45009ff76) again; then those that came meanwhile, `halves-keep-relations` (72224a190), `totals-never-invented` (a46560462), `deep-ends-016` (a2cb6830d), `notes-true-016` (b17858280), `desktop-session-016` (1592da20f), `last-faults-016` (e972ea6cc) and `first-rows-016` (44b0a0407). Of `window-speed-016`, `never-stops-016` and `review-joins-016-b` the code was read, or its size only for the last. No code and no line of the changelog was lost.
- **The doubts, written down before any was tried, and what became of each.**

  | | Between | Doubt | What became of it |
  |---|---|---|---|
  | 1 | `many-readers-016`, `past-memory-016` | a scan taken from another evaluation is reserved until the question ends, one's own until its part of the groups does: two ways for one thing | **wrong, corrected**: a question by parts was refused where its scans were already there, and answered where it made them |
  | 2 | `many-readers-016`, `never-stops-016` | the question served first waits for the memory of the others while it makes a scan, a relationship's codes or a column; one of the others waits for that very thing, and holds its memory | **wrong, corrected**: both stood until the time of one was over (8 s in the test, whose limit it is; a query has 30 s by default). Whoever waits gives way when the first one lacks room |
  | 3 | `past-memory-016`, the turns of G961 | a want of room told before it is asked for names the query's cap where there is one, though the others hold the memory | **wrong, corrected**: the question was refused for good, not asked again in its turn |
  | 4 | `slower-lines-016`, `past-memory-016` and `small-machine-plan` | counting the first rows wants memory of its own | **wrong, corrected**: without it the visual was refused, where its first rows are made without the count |
  | 5 | `slower-lines-016`, `small-machine-plan` | `grid_of`, settled by hand: the first rows counted before the evaluation by blocks | right: the same rows and numbers; no test saw that way taken out, one does now |
  | 6 | `slower-lines-016`, the roles | a table between the facts and the grouping whose blank row several roles hide | right, for each set of five roles |
  | 7 | `past-memory-016`, the roles, the forks, stops | ranges and regions of groups under a role, beside others, or stopped | right in the random questions |
  | 8 | `small-machine-plan`, `past-memory-016` | the cells asked alone, then numbered by a part of the groups | right as read, and in the random questions |
  | 9 | `many-readers-016`, the clock | a role judged by the values of one column whose filter reads the clock, fails in a row or has no memory | right |
  | 10 | `slower-lines-016`, `past-memory-016` | the cells of an expression that are kept are neither reserved nor let go of between parts | as read: up to 65,536 cells for each expression and part, counted with what the session keeps once the question ends, not while its parts are made. Not measured. Left |
  | 11 | `filters-never-dropped-016`, the others | the note of a refused visual says that a filter was left out | right: no way is left that leaves one out but those it says |
  | 12 | all | a session left open beside one just opened | right, its totals and what was cut short too |
  | 13 | `halves-keep-relations`, G1077 | two guards for the days that rows lead to under another relationship | each is enough alone; without both, two tests fail. Both kept |
  | 14 | `totals-never-invented`, `filters-never-dropped-016` | the groups a measure filter keeps are left by a decomposition tree for the next visual | right as read: each visual writes its own first |
  | 15 | all | tests that a merge left asking nothing | **found, corrected**: see below |
  | 16 | `many-readers-016`, the notes | `beyond-ram.md` says that nobody waits for one who waits | it was no more true (doubt 2); it is again, and says how |
  | 17 | `desktop-session-016`, the judged questions | days with holes are moved, where a question was refused | **a test failed on the joined tree, corrected**: two judged questions still expected the refusal; they are held to their values again, which are right |

- **Tests that guard nothing any more.** 42 corrections of these lots were taken out, one at a time, and their tests asked. 25 were seen by a test there was, two cover for each other (doubt 13). **Nine were seen by none, and are by a test now**, each seen failing: the count before the evaluation (`the_first_rows_asked_alone_are_counted_before_the_whole_is_made`); the first rows where the whole has no room, whose test asked it no more since the first rows are counted (`the_first_rows_of_many_groups_are_made_where_all_of_them_do_not_fit`, smaller budgets and a value of other rows);
  what is told to a reader who leaves a role, which was "a column this needs cannot be read now under your roles", and what is not read whole, given to nobody (`who_leaves_a_role_is_told_so_and_what_was_not_read_whole_is_not_shared`); a column that waits for the others' memory, asked before the others give it back (`a_question_refused_among_others_is_answered_in_its_turn`: it passed by a race); the measure filters of a visual shown without its formatting (`a_filtered_visual_shows_its_figures_or_says_why`), a top N that cannot be applied (`a_top_filter_that_cannot_be_applied_leaves_no_figure`); the first of the rows a role fails for (`a_condition_fails_only_for_the_rows_that_reach_it`), and a relationship needed by several at once (`a_relationships_codes_are_made_once_for_all`).
  **Six are not seen, for they change no answer**: a role judged once for each value, the scan of a part's cells alone, the cells asked read alone (time and memory only); a hidden blank row that is not counted and the first values as a filter for their own rows alone (1,600 drawn tables each, none otherwise: they are careful, not needed by what is drawn); a measure filter that cannot be read at the very end, which nothing reaches.
- **Random questions.** `several_readers_at_once_are_told_what_each_is_alone`: four readers of one session, most of one role, forks at once, a memory of 30 to 200 KB at times, items of calculation groups, columns that read the clock; 216 answers as those of a session just opened by the general evaluator, 24 refused for memory, in 5 models. `visuals_of_a_session_left_open_are_those_of_one_just_opened` draws filters on measures now.
- **Left.** What doubt 10 says. The process of a server under a limit was not tried: the two who wait for each other were made to meet in a test, how often they do on a server is not known. Windows, macOS.
- **Priority.** P3 for what is left.
- **Closed 2026-12-31, branch `claude/memory-told-and-held`.** Doubt 10: the cells kept are reserved while the question runs, take a third of what they did (one list, not one for each cell), are not kept where there is no room, nor from one part of the groups to the next, which nobody asks again (`the_cells_kept_are_counted_with_the_question`).
  A server was tried under a limit: four askers for 20 s, 2,972 answers on two models, nobody stuck, none refused or wrong ([G961](../gaps-open.md#g961-a-server-asked-by-several-takes-more-memory-than-its-limit-for-moments-what-is-left-2026-12-28)). Windows and macOS: with [G1120](../gaps-open.md#g1120-the-limit-that-follows-the-machine-on-a-real-windows-and-a-real-mac-2026-12-29).

### G431. The benches look for the command line under the desktop app's name (2026-12-23, closed 2026-12-31)

- **Gap.** `cli_binary` (`xtask/src/bench.rs`) builds `bicraft-cli`, then opens `target/release/bicraft`, the
  desktop app's name. Where the app was never built in release, `cargo xtask bench` stops before its first case
  ("not found (build it or drop --no-build)"); where it was, the cases that start a process (process start and
  projects, MCP) start the app instead.
- **Want.** `bicraft-cli`, as `xtask/src/templates.rs` does. Until then, copy the release `bicraft-cli` to
  `target/release/bicraft` and pass `--no-build`: how the two benches of G319 were run.
- **Where.** `cli_binary` in `xtask/src/bench.rs`.
- **Effort.** S.
- **Closed (2026-12-31, branch `claude/benchmarks-page`).** The benches start `bicraft-cli`; a folder that holds the app alone is refused with the name that is missing. The other commands of `xtask` that look for a built
  program (`templates`, `doc-commands`) named the right one. Test `the_benches_start_the_command_line_and_not_the_desktop_app`, seen failing with the former name.

### G815. Places that show a project's missing rows without a way on (#50) (2026-12-25, closed 2026-12-31)

Found by the walk of G814; the table is in [desktop.md](desktop.md#files-a-refresh-reads).

- **Left.**
  - The DAX query view gives the engine's refusal in English, with `data_root`, `--data-root` and a `bicraft-cli` command, instead of
    **Load data** as the Data view does. S.
  - Reading view and the browser app over `bicraft-cli view FILE` draw made-up values without **Data not loaded**: their
    status bar has no button on the data. The browser cannot allow a folder; it could say to start with `--data-root`. S.
  - Where no folder can be chosen (a server, the browser), the Data view and the Power Query editor give the refusal that
    names `data_root`. S.
- **Where.** `crates/ui/src/dax_query.rs`, `crates/ui/src/data_view.rs`, `crates/ui/src/pq_editor.rs`, `crates/ui/src/app.rs` (the status bar).
- **Effort.** S. **Priority.** P3.
- **Closed (2026-12-31, lot `first-hour-of-use`).** `crates/ui/src/data_age.rs` (`unread`) says it for every place: **Load data** where the window may
  allow a folder, else who can and how (`bicraft-cli view FILE --data-root FOLDER`; on a server, the desktop app). The status bar of the Reading view and of the browser app has
  **Data not loaded** when rows are missing. Tests, in `file_access_ui_tests.rs`: `a_dax_query_over_rows_not_loaded_offers_to_load_them`,
  `the_reading_view_leads_to_the_missing_rows`, `the_page_of_a_file_says_how_to_give_the_folder` (the browser app by its settings, not in a browser).

### G1119. Clicks drawn at random stop on controls that say too little, in 0.15.2 as well (2026-12-29, closed 2026-12-31)

- **What.** The soak of the window (`random_input_keeps_the_window_responsive`) ends within minutes when it is asked for more than its 150 actions: the suites' checks of accessibility find four things that a screen reader's user meets. Nothing stops in the program itself: the checks are the tests'.
  - Two buttons **Cancel** in the Power Query editor at once, which nothing tells apart.
  - The text of a query, **Query M**, greyed without saying why.
  - The **Hue** and **Alpha** sliders of a colour, and its square of shades, without a role.
  - Japanese chosen as the language of a window whose computer has no font for it: the program draws boxes, the test stops on it (`allow_missing_glyphs` for that test).
- **To see it.** `BICRAFT_UI_SOAK_ACTIONS=40000 BICRAFT_UI_SOAK_SEED=N cargo test --release -p bicraft-ui --lib random_input`: N = 39595 for Cancel (30 s), 7919 for the query, 55433 for the colours, 47514 for the font, in both versions.
- **To do.** Correct the first three, with a test of each; then a long soak can run at night. S (estimated).
- **Where.** `crates/ui/src/pq_editor.rs`, the colour picker (egui's own), `crates/ui/src/tests/named.rs`, `greyed.rs`.
- **Priority.** P2: a screen reader's user cannot tell what a button cancels.
- **Closed (2026-12-31, lot `first-hour-of-use`).** Each small form of the Power Query editor is a part of its own, named (`widgets::part`); a query's text greyed says that the window is busy; the colour box is
  BIcraft's own (`crates/ui/src/colour_picker.rs`): a square, a hue bar and red, green and blue values, each with a role and a name, moved by the arrows (egui's Alpha did nothing here and is gone);
  the soak draws boxes for a language without a font. Test: `a_colour_is_changed_from_the_keyboard`. The soak with the four seeds: see the progress log.

### G470. Surfaces no test opens (2026-12-23)

- **Gap.** The test of every surface ([design.md](design.md#every-surface)) opens a dialog as its command does, with nothing chosen and no answer from the engine. It does not open the menus of a right click, the drop-downs inside dialogs, the menus in a menu, the Power Query editor's tabs and forms, a dialog filled with an answer (the Navigator with tables, an import's report), tooltips, nor the start screen without a file. The contrast of icons is not measured, only that of texts and of the outline of fields, lists and check boxes. A dialog that no command opens is seen only once it is listed.
- **Also seen, left as it is.** In the smallest window the File view's Open and Export pages scroll sideways, their list keeping its width: a list folded over the task would serve better.
- **Want.** The same measures on these, from what each surface declares rather than from a list.
- **Found by.** G257.
- **Effort.** S–M. **Priority.** P3.
- **Done (2026-12-31), branch `claude/words-and-keyboard`.** The test of every surface opens the menu of a right click on what each surface shows, the menus in a menu, the
  drop-downs inside dialogs and the tooltips, and measures the contrast of icons (3:1). The Power Query editor's tabs with the form or the menu of each button, the
  Navigator with tables, the notes of an import and the start screen are read the same way (`filled_surface_ui_tests.rs`). In a narrow window the lists of
  the File view's Open and Export pages fold in a drop-down, and nothing scrolls sideways at 640 × 420
  (`the_file_views_lists_fold_in_the_smallest_window`). Found and mended: a long name in the
  applied steps of the Power Query editor lay over the word that says whether the step is folded; it takes a second line now. Tooltips are not looked at over the
  forms the palette opens, whose fields are named.

### G1333. A picture of one page waits for the figures of every page (2026-12-31, closed 2026-12-31)

- **Gap.** `report.render {page}` draws one page but takes a snapshot of the whole report first: the visuals of the other pages are computed too. Over 100 million rows, the first page of a report of four takes 4.5 s this way (measured, 4 cores).
  The window does not wait so: it computes the page shown and draws it, then the others. Agents and scripts that ask for one picture (`report.render`, `bicraft-cli render`) wait for what they did not ask.
- **Found** while the figures of [benchmarks.md](../benchmarks.md) were measured (branch `claude/benchmarks-page`), not corrected there.
- **Want.** The snapshot limited to the pages drawn, with the same picture and the same statuses; the visuals of a page that read another (tooltip and drillthrough pages) still have what they need.
- **Where.** `SnapshotLimits` in `crates/engine/src/render.rs`; `report.export_pdf` with `pages` is to be looked at too.
- **Effort.** S (estimated). **Priority.** P3.
- **Closed (2026-12-31, branch `claude/slicer-clicked-again`).** `report.render {page}`, `report.export_pdf {pages}`, `report.contrast`, the check of faint labels, the zones shared between visuals and a server's picture of a page (`api/drawn`, `api/contrast`) evaluate the pages they draw alone (`Session::snapshot_of_pages`). The pages are chosen before any figure is asked for. Tests: `one_page_drawn_leaves_the_others_uncomputed`, `a_page_drawn_alone_leaves_the_bound_values_of_the_others`. The 100 million rows it was seen on were not timed again.

### G730. The measures of a page: what is left (2026-12-24, closed 2026-12-31)

Year to date, last year, a moving average, a share, an average for each customer, a rank inside a group, new and returning
customers, subtotals, eight measures in one visual, ten visuals after a click: what a report's page asks, and not one sum.

- **Done (2026-12-24, branch `claude/twice-as-fast-measures`,
  [Members counted in the cells](storage-engine.md#members-counted-in-the-cells-preview_eval_membersrs-preview_eval_spansrs-2026-12-24-g730),
  [Work done once for a page](storage-engine.md#work-done-once-for-a-page-2026-12-24-g730)).** Averages for each member, members
  that pass a comparison and periods that move with the cell are read from one or two grouped scans, without a list of rows in
  each cell. The rows the filters keep, the columns read there, the state of aggregations alike, subtotals and ranks inside a
  group are made once for the visuals and the measures that share them. The bench is `oracles/open-bench/page.py`.
- **Done (2026-12-25, branch `claude/rare-wrong-answers-left`), a wrong answer.** The sum of a moving period under `CALCULATE` added a row once for each
  date that leads to it: `CALCULATE([Aims], DATESINPERIOD('Date'[Date], MAX('Date'[Date]), -30, DAY))`, `Aims` the sum of a budget by month related many-to-many to the
  months of the calendar, gave up to thirty times the budget. It is left to the evaluator where a row has several dates (`Engine::span_node`); an iterator over the dates
  counts it for each, rightly. The running totals and the other periods asked it already. Found by `measures_over_other_days_answer_as_the_general_evaluator`
  (seed 7100001, query 10). 0.14.0 does not have the path, nor the fault. Test: `a_moving_period_adds_a_row_of_several_days_once`.
- **Left.**
  - Which questions still cost the most, and why, is in `oracles/open-bench/PAGE.md`.
  - The first visuals of a page under slicers read the whole fact up to three times: the total, the months (a year filtered by the
    grouping notes no row), a year to date.
  - Done since: new customers, an average for each member of a sum of doubles, a comparison whose member side sees the cell and the subtotals of sums of
    doubles are one reading each ([Members of a period](batch-evaluation.md#members-of-a-period), [Rows between two limits](batch-evaluation.md#rows-between-two-limits)).
  - The visuals of a page are evaluated one after the other. The rows known are kept for each session, not shared by the
    readers of a server.
- **Where.** `preview_eval_members.rs`, `preview_eval_spans.rs`, `preview_eval_refold.rs`, `Engine::shared_rows`
  (`preview_eval_storage.rs`), `crates/scan/src/keep.rs`.
- **Effort.** M. **Priority.** P2.
- **Closed (2026-12-31, branch `claude/slicer-clicked-again`).** The rows that the slicers of a page keep are lent to the readers beside one another and come back ([Concurrency](../dev/web-deployment.md#concurrency-on-one-workspace)). The visuals of a page stay one after another: each uses every thread, and twelve questions asked at once over 2 million rows end about when they would one by one.

### G756. Keys that lie far apart, and lookups: what is left (2026-12-24, closed 2026-12-31)

- **Gap.** What a request through whole numbers far apart costs (cause 7 of
  [G686](../gaps-open.md#g686-the-slowest-questions-of-unseen-data-what-costs-them-2026-12-24)) followed the range of the numbers. Since G652
  a relationship's keys have a dictionary; a column no relationship uses, or a file written with offsets, still paid: a bit for each number of
  the range and for each thread when the column was read, 268 MB of counts beside it, and a search there for each row
  of each scan. The bench of keys (`oracles/open-bench/keys.py`: whole numbers of nine digits, in a row, Currency, dates with times,
  texts) then showed two larger losses, on keys of every kind: `LOOKUPVALUE` read its table for each call, and `TREATAS`
  looked every value of its list up again in each cell.
- **Done (2026-12-24, branch `claude/distant-keys`; [storage-engine.md](storage-engine.md#ids-far-apart-cratesscansrcidtablers-g652)).**
  - An id's place is found in a list as long as the ids held; the places of the rows are kept beside the ids from the first scan that
    groups or filters by them; the ids met by a reader are hashed when their range is far wider than the rows.
  - `LOOKUPVALUE` reads the rows of its value, listed once; over the rows of a table, by a column of theirs, it is a column
    of the evaluation by blocks. `TREATAS` of a column's values matches two columns' codes once, kept by the session with those
    of the relationships, and is evaluated once for all the cells whose filters do not reach its list.
  - BIcraft's own times, 1 M rows, 100,000 keys of nine digits, 4 threads, nothing kept, before and after, on a cloud machine of 4 threads:

| Question | Before | After |
|---|---:|---:|
| `TREATAS` of 50,000 keys, one value | 24.6 ms | 4.3 ms |
| The same in 12 cells | 196 ms | 5.3 ms |
| `SUMX` of a `LOOKUPVALUE` over 50,000 keys | over 30 s | 3.0 ms |
| The same over 1 M rows | over 30 s | 7.3 ms |
| The hundred largest keys of a column of no relationship | 56.5 ms | 11.2 ms |
| Distinct keys of that column in 12 groups | 12.3 ms | 1.8 ms |
| Sums through a relationship, active, inactive, many to many | 1.9 to 2.3 ms | 1.4 to 2.3 ms |
| Memory once all are asked | 858 MB | 119 MB |

  The first run of a question also reads its columns and matches their keys: 210 ms at most, for texts.
- **Left.**
  - A sum under a filter on a table of 1 M rows, through 10 M rows of facts, and a grouping by a column of 1 M values, wait for memory: tables of 1 M entries read in no
    order. The branch `claude/twice-as-fast-joins` (G728) works on them. The rows of a table that a filter reaches
    through both directions are found by one request for each cell, there too.
  - `LOOKUPVALUE` with two search columns, or a key that is an expression, is evaluated row after row; its rows are found at once. S.
  - `LOOKUPVALUE` or `TREATAS` of whole numbers past 2^53 reads its values one by one. S.
  - Texts are matched by keys of one allocation each: the first run of a lookup by 100,000 texts takes 0.2 s. S.
  - A column added up and grouped by has its ids and its places in memory, 21 bits a row more at most for 2 M values. Segments read on demand look each id up.
- **Where.** `crates/scan/src/idtable.rs`, `idset.rs`, `packed.rs` (`number`), `crates/engine/src/preview_eval_lookup.rs`,
  `preview_eval_pred.rs` (`codes_there`), `preview_eval_rels.rs` (`build_ints`, `equal_texts`), `preview_eval_cells.rs` (`reads`).
- **Effort.** Given at each point. **Priority.** P3.
- **Closed (2026-12-31, branch `claude/slicer-clicked-again`).** A filter on a table of many members is a bit for each, read with the rows, in a query of one value, and the next choices of a slicer are read from what is kept (G728, G960). The lookups by two columns and by expressions, and the texts matched on every thread, were done by other lots.

### G1225. Clicks on a late window: what is left (2026-12-30, closed 2026-12-31)

- **What.** [G1224](#g1224-the-first-click-on-a-reports-button-was-lost-on-a-slow-page-2026-12-30-closed-2026-12-30) made a single click and a tap count whatever the window draws meanwhile. Left:
  - **A double click** still goes by the time of the frames: egui takes two clicks for one double click when their frames are less than 0.3 s apart, so on a window late by more it is two clicks (the rename of a page's tab, a text box opened to be edited). Read in the code, not measured.
  - **The page tabs of the editor** are known by their place: a page moved by somebody else between a press and its release gives the click to the tab that took the place. The tabs of the reading views are known by their page.
  - **A press held 0.8 s or more on a late window** may count as a click: only the frames on time count, so a hand that holds during a drawing of a second is not told from one that let go.
  - **What the editor selects** is the visual at the pointer when the click ends: one moved by somebody else during the press is not the one selected.
  - **Not tried**: a real phone, Firefox and WebKit (`clicks.rs` drives a mouse and a finger in Chromium alone), Windows and macOS.
- **To do.** The time of the browser's own events (`timeStamp`) would tell all three apart in the browser. S (estimated).
- **Priority.** P3: rarer than the click, and done again by the next one.
- **Closed 2026-12-31, branch `claude/phone-and-browser`.** In the browser a press and the time between two clicks are what its events' own dates say (`press.rs`, `Hand`), on time or not: a double click is one, a press held is none.
  Elsewhere the lateness of the frames is taken off, for a double click too. The page tabs of the editor are known by their page, and the visual selected is the one pressed. Tests: those of `press.rs`, `a_tab_of_the_editor_moved_meanwhile_keeps_its_click`, `a_visual_moved_meanwhile_is_the_one_selected`.
  A press held on a late window of the desktop app, whose frames alone date it, may still count as a click there. A real phone, Firefox and WebKit are tried with [G1281](../gaps-open.md#g1281-the-report-on-a-phone-what-is-left-2026-12-30).

### G1283. A page laid out again for a phone, and a visual over its screen: what is left (2026-12-30, closed 2026-12-31)

- **Asked** by the owner on 2026-12-30: reading on a phone as in his five drawings, the desktop untouched, the app's icons and colours. This lot has drawings 1 (read), 3 (explore with the finger) and 5 (turn).
- **Done** ([desktop.md](desktop.md#a-page-laid-out-again-for-a-phone-2026-12-30)): `recompose.rs` (one column from the page's own drawing: its panels, tiles, captions, order and heights), `phone_visual.rs` (a tap, the value
  in large, the change from the same measure of an earlier period, drill, table, back by the arrow, a swipe, Escape or the browser, turned with its value), `phone_tiles.rs` (a long page small at once, then sharp piece by piece in the browser).
- **Choices.** The change between two figures is said only where the model says the second is the first at an earlier time; two other lines are given side by side without a percentage. On the page as on the computer a tap selects, as before.
  The state of the visual open is the session's (`view.interact`), so a page of `bicraft-cli view` opened again shows it still open, as focus mode did.
- **Left.**
  1. **No real phone**: Chromium with emulated fingers and a processor slowed four times. A dense screen's memory, Safari's own swipe back, and a notch are not tried.
  2. The renderer keeps a quarter of a chart's height for category names written upright, as Power BI Desktop does: over a phone's whole screen some of it stays empty. (Since 2026-12-31 dates, months and numbers lie flat there, G1293; other names are still turned.)
  3. (A limit, nothing to do.) The segments and the list under the drawing 3 (the same figure by country, by channel) have no counterpart: the drill icons and the table are there in their place.
  4. (A limit, nothing to do.) A title cut with an ellipsis on the page is whole only once its visual is open; a page drawn as one picture with its figures in it cannot be laid out again.
  5. (A limit, nothing to do.) A visual whose rows are read further as one scrolls keeps the page's height; a page past 19,000 report pixels stops there.
  6. With no report open, a reader's window says "Nothing open": it is in [G510](../gaps-open.md#g510-the-user-guide-what-following-it-left-2026-12-23).
  7. The mobile layout of the Inspiration template cuts the title of its contents page in French ("Que voulez-vous montrer ?" on two lines): the template's own layout, seen in this lot, not corrected in it.
  8. A panel that its picture cuts in small parts (the arrows of Supply chain) gives its colour to the first part only; the texts stay readable on the page's own.
  9. In the browser on a slowed processor, a piece of the page being made sharp holds a touch for 0.1 to 0.3 s, and the first page waits 8 s for the app to be compiled.
  10. The home of reports is in [G1311](../gaps-open.md#g1311-the-reports-of-a-server-from-a-phone-what-is-left-2026-12-31); the filters are done since 2026-12-31 ([G1293](../gaps-open.md#g1293-the-filters-of-a-page-under-the-thumb-what-is-left-2026-12-31)).
- **Priority.** P3.
- **Closed 2026-12-31, branch `claude/phone-and-browser`.** Point 2: on a phone the names under a chart keep no more height than they take, and the drawing has the rest. Point 9: the pieces are kept when the rest of the report arrives, and a visual more than four times as high as its piece is drawn as on the whole page; smaller pieces were tried and left, a frame costs the same whatever its piece ([desktop.md](desktop.md#a-page-laid-out-again-for-a-phone-2026-12-30));
  the first page is the server's own picture since [G1309](../gaps-open.md#g1309-a-served-report-opens-on-a-phone-what-is-left-2026-12-31). The other points are limits described above. A real phone is point 1 of [G1281](../gaps-open.md#g1281-the-report-on-a-phone-what-is-left-2026-12-30).

### G514. What a frame still spends on a long text and a large model (2026-12-24, closed 2026-12-31)

- **What.** Seen while measuring frames on six documents
  ([benchmarks-log.md](benchmarks-log.md#where-the-time-of-a-frame-goes-2026-12-24)). Each costs one document only, so it was left:
  nothing is tuned for a single one of them.
- **Done** (2026-12-31, branch `claude/authoring-gestures`).
  - **A long text**: its layout is kept from one frame to the next (`crates/ui/src/laid_text.rs`), in the formula bar, the DAX query and TMDL views and the dialogs' DAX editors. Nothing is coloured, copied or hashed again
    while the text stays the same, and an edit lays out the lines it changed: one of 500 in `a_frame_without_a_change_costs_nothing_and_an_edit_its_line`. What egui lays out after it starts its fonts again is laid out anew.
  - **The lists of a large model**: the right-hand list lays out the rows in view, as the Model explorer's tree already did (`the_list_of_tables_lays_out_the_rows_in_view`).
  - **A page's picture replaced** was already freed on a thread of its own, with its map (`crates/ui/src/discard.rs`), and only the pixels that changed are converted (`pages::show_in`): looked at again, nothing to correct.
- **What was left**, as written on 2026-12-24.
  - A measure of 10,000 lines in the open formula bar: about 6 ms a frame, 7 of 10 of them in text. The colours are worked
    out once per change, but the whole job (one section per run of a colour) is copied and hashed at every frame for
    egui to find its layout again. The DAX query, TMDL and dialogs' editors do the same. Keeping the layout itself
    (`Arc<Galley>`) would avoid both; it must be dropped when egui starts its font texture again, or the letters point at
    the wrong places.
  - The Model view of 500 tables: about 10 ms a frame, a quarter of it the lists of tables in its two panes, laid out
    whole though some twenty rows show (`summary_panel` in `model_view.rs`, `table_ui` in `model_explorer.rs`; first seen
    in G70), a quarter the tessellation.
  - New data on a page: the picture replaced, with its map of what is under the pointer, is freed on the window's thread
    (about 15 % of those frames), and its pixels are converted there (9 %).
- **Not measured.** Arabic with a face that has its letters (the tests have the bundled fonts only).
- **Only elsewhere.** The GPU's part of a frame and the frames of a real window on Windows were not measured.
- **Effort.** S each. **Priority.** P3.

### G1275. A page seen while its next drawing is made (2026-12-30, closed 2026-12-31)

- **What was seen.** On GitHub's Windows runner, busy, 5 of the 60 frames of a visual's resize in `a_large_report_stays_responsive` had the visual away from its outline. The test told the truth: a user sees it on a slow or busy machine.
- **Why.** While a visual is resized the page is laid out again with it at its outline, a new drawing at most every 0.05 s (`live`, `crates/ui/src/canvas.rs`). Two faults:
  - a drawing that took longer than that came when the next one was already asked for, and was never shown: the visual was only stretched, during the whole drag;
  - the window knew where the visuals are in the last eight drawings asked for. After quick drawings, then eight slow ones, the drawing on screen was forgotten: the outline went on, the visual stayed at its old size.
- **Done** (2026-12-30, lot `resize-without-a-blank-016`): the drawing on screen stays known; one finished late is shown; after the release the last one stays until the page is drawn at the new size, where the drawing from before the resize came back.
  At most nine drawings are known, their rectangles alone; the pages kept (eight, 30 million pixels) and the page's one texture are as before.
- **Counted**, with drawings that take a counted number of frames, 60 a second, over a drag of 60 moves in a window of 1600 x 960 (900 x 700 in brackets):

  | Drawings | Frames with the visual away from its outline, before | Now | Frames not laid out during the drag, before | Now |
  |---|---:|---:|---:|---:|
  | 1 frame each | 0 (0) | 0 (0) | 1 (1) | 1 (1) |
  | 4 frames each | 0 (0) | 0 (0) | 58 (56) | 4 (4) |
  | 15 frames each | 0 (0) | 0 (0) | 58 (56) | 15 (15) |
  | three at once, then 2 frames each | 41 (39) | 0 (0) | 42 (40) | 1 (1) |
  | three at once, then 3 | 34 (32) | 0 (0) | 35 (33) | 1 (1) |
  | three at once, then 4 | 27 (25) | 0 (0) | 28 (26) | 1 (1) |
  | six at once, then 4 | 24 (22) | 0 (0) | 25 (23) | 1 (1) |

  After the release, 3 to 7 more such frames in the last four lines, none now.
- **Looked at beside it, nothing to correct**: the window made narrower and wider, zoomed, a pane closed, its screen's scale changed, a visual enlarged and left, with drawings of 1, 4 and 15 frames and with none that ever comes: the page has a drawing on every frame, before the change as after (the visual enlarged was tried after it only).
  So has it drawn between two frames, as in the browser. The Model view's diagram is drawn anew at each frame, without a picture; the window shows no thumbnails of pages, and those of templates and icons are made in the frame that needs them.
- **Done** (2026-12-31, branch `claude/authoring-gestures`).
  - Going to the phone layout, to another page or to a visual enlarged, the drawing of before stands in at its own shape, not stretched, and neither the pointer nor what is laid over the page reads it (`a_drawing_of_something_else_is_neither_stretched_nor_read`).
  - The header of a visual keeps to the part of the page in sight (`a_header_stays_off_the_panes_when_the_page_is_wider_than_its_place`).
- **Not tried**: the Windows runner itself, and a real browser; only the two ways of drawing they have.

### G814. A project over files saved without its rows (#50) (2026-12-25, closed 2026-12-31)

- **What.** A project made from a CSV file, saved by 0.14 and opened again: no rows, and the Data view gave the engine's
  refusal, which names the parameter `data_root`. 0.15.0 had the way on (Refresh asks for the folder, **Load data** in the Data
  view, rows kept with the project), but nothing said that the rows were missing: the status bar was silent, and the
  report drew made-up values.
- **Cause.** `model.data_state` left out every table without a connector, as if its query ran by itself. A query over local
  files does so only once a folder is allowed.
- **Done** (2026-12-25, branch `claude/issue50`, [desktop.md](desktop.md#files-a-refresh-reads)). Such a table is `not_kept` until a
  folder is allowed, and `files` says that a refresh needs one. The status bar says **Data not loaded**; its dialog names the
  folder and goes on in **Allow access to files**. With a folder allowed nothing changes. Tests:
  `tables_over_files_are_missing_until_a_folder_is_allowed`, `a_table_over_files_beside_kept_ones_is_missing`,
  `a_project_over_files_says_that_its_data_is_not_loaded`, `a_project_over_files_says_it_in_french`. One question since
  2026-12-31, which names the folder and takes another.
- **Closed on 2026-12-31.** The projects the released versions wrote, 0.14.0 among them, say which table waits for its file once it reads one and their rows are not beside them
  (`a_project_of_an_older_version_says_that_its_rows_are_missing`).
- **Where.** `crates/engine/src/kept_data.rs`, `crates/ui/src/data_age.rs`, `crates/ui/src/file_access.rs`.
- **Effort.** S. **Priority.** P3.

### G1253. The rows of one identifier are looked for among all the texts each time (2026-12-30)

- **What.** `CALCULATETABLE(T, T[Id] = "…")`, the list of rows behind one order, takes some 80 ms at 10 M rows each time it is asked, though the storage finds its row in 3: the rest is spent on the filter, before the rows. A chart filtered on the same identifier (`TREATAS`) takes 5 ms from its second time on.
  In 0.16.0 the first such chart made a table of all the texts (some 360 ms), and the lists asked after it took 2 to 3 ms. Since [G1128](../gaps-open.md#g1128-the-first-question-of-a-column-does-not-make-all-of-it-ready-what-is-left-2026-12-29) the chart takes 47 ms and makes no table: the lists stay at 80.
- **Evidence.** Seed 935102, 10 M rows, 4 threads, 0.16.0 and 0.16.1 by turns, three processes each: `freight` N11 2.1 → 61 ms, `captures` N08 2.3 → 61, `wide` N07 2.3 → 59, `claims` N07 2.5 → 56, `tasks` N06 2.2 → 52, `ledger` N07 1.1 → 17. Asked before any chart, both versions take 80 ms.
  Lost as well when asked again: `meters` 10 (least, largest, average) 5 → 27 ms, `meters` N04 45 → 67, `scenes` 18 17 → 30; why was not looked for.
  Asked the first time, a distinct count alone is 0.2 to 1 ms → 133 to 158 (`captures` 27, `calls` 05, `events` 13), `scenes` 21 21 → 256, `members` 30 220 → 460. In all, first runs and loading are quicker than in 0.16.0; what each of these paid was not told apart.
- **What to do.** Have the filter of a list keep the rows it found, as that of a chart does. No code of the engine was changed in this lot.
- **Priority.** P3: under a tenth of a second.
- **Closed (2026-12-31, branch `claude/search-and-lists-of-values`).** A list filtered on one text looks for it once among the column's and keeps its code, as a chart does (`texts_looked_up`). Three sets of 5 M rows, 4 threads, a column already ready: 485 to 655 ms → 2 to 3, in French, Russian and Japanese models. The first question still makes ready every column the list shows. The three lines of `meters` and `scenes` that were slower were not looked at again.

### G233. Sorting the rows of large visuals (2026-12-22)

- **Gap.** Sorting the rows of a large table, matrix or slicer builds text sort keys again at every comparison, on one thread (a table of 2 M customers: 111–129 s; 14–21 s in a prototype).
- **Evidence.** Finding 1 of the [engine review of December 2026](design-engine-review-2026-12.md): its workload, load, places in the code and risks. BIcraft's own numbers.
- **Want.** The change that finding describes, with results identical to today's (last digits of doubles only where the review says so), checked against the general path.
- **Done (2026-12-22).** Rows of visuals, `ORDER BY`, `SAMPLE`, `TOPNSKIP`, `SUBSTITUTEWITHINDEX`, the Data view's sort and a filter's value list sort by keys made at most twice, in blocks on the scan pool, in the same order (a table of 2 M customers: 10.9–13.8 s, 93–122 s before). A `SUMMARIZE` past 2,000,000 rows is refused from its columns' codes before its rows are read.
- **Done (2026-12-22, second step).** Ranks of a large text column are sorted by blocks in parallel, their keys never all held; `MIN`, `MAX`, `FIRSTNONBLANK`, `LASTNONBLANK` and a small `TOPN` no longer rank the whole column (`MIN` of 2,000,000 names: 0.5–0.6 s, 13.3–17.7 s before).
- **Done (2026-12-23, third step).** `MIN` and `MAX` of a text over some rows compare the values those rows hold; the column is ranked only once they have compared twice as many. A `SUMMARIZE` within its limit groups the rows by their columns' codes and reads only the first row of each group as values. A sort key is bytes, an eighth of its size before for an ASCII text. 1,000,000 distinct texts: `MIN` over a tenth of the rows 2.5 s → 0.02–0.06 s, 60,000 groups of 1 M rows 2.6–4.0 s → 0.19–0.27 s; the 10 M rows above were not measured again ([benchmarks-log.md](benchmarks-log.md#one-order-of-texts-g253-and-g233-2026-12-23)). ([storage-engine.md](storage-engine.md), "Ranks and ends of a large column").
- **Done (2026-12-23, fourth step).** `MIN` or `MAX` of a text by group, under a filter that leaves few
  rows, ranks only the values those rows hold (`few_ranks`; 1 M distinct texts, one month of 60, by product: 1.5–1.7 s → 0.19–0.22 s,
  [benchmarks-log.md](benchmarks-log.md#tables-iterated-in-the-cells-2026-12-23)).
- **Done (2026-12-23, fifth step).** A `SUMMARIZE` whose expressions are aggregations of the table
  it summarizes is one scan for all its groups, and a column `ADDCOLUMNS` gave the rows is grouped
  by numbers as the others are (2 M rows: refused past 9 s → 0.38 s, and 4.98 s → 1.59 s,
  [benchmarks-log.md](benchmarks-log.md#conditions-made-of-measures-functions-by-blocks-and-running-distinct-counts-2026-12-23)).
- **Done (2026-12-24), tables of details.** The first rows of a table without a measure (`TOPN` over
  `SUMMARIZE`, or `SUMMARIZECOLUMNS` of columns), and of `ADDCOLUMNS(SUMMARIZE(…), "x", [measure])`, are picked
  from the combinations of codes the facts hold, not from every row as values, and a key that is a text is compared
  once per value, by a key made once (1 M rows, customers and products: 1,096 → 170 ms;
  [storage-engine.md](storage-engine.md#limits-that-follow-the-data)).
- **Done (2026-12-24, sixth step).** Each name's sort key is made once, in parts that share the work evenly: the first
  502 of 495,000 customers by name 3.6 → 0.49 s with the above. A table whose facts miss keys still goes the long way
  ([benchmarks-log.md](benchmarks-log.md#four-speed-lots-on-one-tree-2026-12-24)).
- **Left.** `MIN` or `MAX` of a text by group over most rows still ranks the column, once (0.11 s →
  0.10 s for 200,000 names by city). Done since: a `SUMMARIZE` with any expression, and `ADDCOLUMNS` around it, are computed for all the
  groups at once by the plan by blocks ([batch-evaluation.md](batch-evaluation.md#summarize-of-any-rows)).
- **Effort.** S.
- **Closed (2026-12-31, branch `claude/search-and-lists-of-values`).** The least and the greatest text of each group are found by comparing the texts of its rows with those met so far, while the groups are few and nobody ranked the column (`scan::Compared`). First question over 5 M rows: 1,119 to 3,733 ms → 566 to 839. Asked again under other filters it takes 190 to 365 ms, where a ranked column takes 8 to 14; the column is ranked after some eight such questions.

### G813. Questions the joined speed lots made slower (2026-12-26)

- **What.** Of some 1,900 questions asked of 0.15.0 and of the tree that joined the speed lots, 35 are really slower, by 1.1 to 3.2 times (15 to 21 rounds, in an order drawn for each); three
  causes explain 30 of them.
  1. The first groups are looked for first, by one more scan, where one scan of 10 to 25 ms gave the whole table (`leading_parts`, G746): 21 questions, 25 → 37 ms for instance.
  2. A column whose ids lie more than 2^30 apart stays compressed (G800), and a scan of the ranks, the median or the deviation looks each id up among those held (`Packed::fill_places`), where 0.15.0 had
     decoded it: 41 → 129 ms for the least and the greatest of a column of real data.
  3. A `SUMX` of a `FILTER` goes to the vectors (`added_by_thread`, G686) where the values kept, as a filter of the scan, cost half: 16 → 30 ms.
- **Done (2026-12-26, branch `claude/losses-with-causes`).** Cause 2: the places of ids far apart are worked out once for the medians, the percentiles and the deviations too,
  when every row is read (a median by year of the Landsat register 140 → 66 ms, a median and a percentile over 10 M rows 23 → 14); the least and the greatest are those of
  [G824](../gaps-open.md#g824-the-real-public-data-question-by-question-what-is-left-2026-12-25). Cause 3: `SUMX` of a column over a `FILTER` on another of far fewer values than rows is
  its sum under that filter: 29 → 5, 21 → 10 and 35 → 9 ms; level on three others.
- **Done (2026-12-26, branch `claude/combinations-on-every-core`).** Part of cause 2: a scan that groups by such a column, or counts its different values, numbers the ids once and keeps their numbers
  (`Values::ready`, `crates/scan/src/lib.rs`), on every thread.
- **Done since.** Cause 1: its questions were asked again beside 0.15.2, 16 lines of 136 were slower, then one ([G1078](gaps-done.md#g1078-the-lines-that-were-slower-than-in-0152-what-is-left-2026-12-29-closed-2026-12-31)).
- **Left.** Under a filter, the places of ids far
  apart are still looked for by each scan. S to M.
- **Where.** `crates/engine/src/preview_eval_leading.rs`, `preview_eval_storage.rs`; `crates/scan/src/packed.rs`.
- **Effort.** S to M each (estimated). **Priority.** P2.
- **Closed (2026-12-31, branch `claude/search-and-lists-of-values`).** Scans under filters count the ids they look for; once these are as many as the rows, the places are kept and read by the next ones (`Packed::number_when_worn`). The values of the rows a filter keeps are read from the places too, where they were looked for again even when these were kept.
### G1010. The old evaluator leaves the product (2026-12-28, closed 2026-12-31)

- **What.** With the plan by blocks on by default nothing in the product asks the evaluator any more, and some 27,300 lines serve the tests alone. 0.16.0 is to ship without them.
- **Done (2026-12-28, branch `claude/switch-on`).** Tried in a copy that is not kept: cut out, the engine compiles without them ([the map by file, what is shared, the order in six steps](batch-evaluation.md#what-left-with-the-evaluator)). Nothing is deleted: the other lots compare with it. The size of the programs and the time to compile were measured both ways, in the same place.
- **Done (2026-12-28, branch `claude/tests-that-outlive`).** The 129 tests in 48 files that ask the evaluator by its name were read and sorted ([the table](evaluator-tests.md)): what each knows of a right answer is asked of the plan, by 15 new tests of 101 questions with their
  answers written in them, or by the test itself. No answer of the plan was wrong. Each row names the file that a test, or its counts, goes with. The random comparisons need no item that the product compiles in the twenty files that go nearly whole.
- **Left.** Steps 2 to 6 of that order: the entries (S), the shortcuts over cells (M, 8,576 lines, tried alone), those over tables (M), the reference into modules of the tests (M), the switch and its helpers (S), sizes estimated.
  In the tests: `agree` of `preview_eval_cells_tests.rs` is to take the general evaluator for its judge, and three comparisons of `preview_eval_dq_asked_tests.rs` need a bound of their own on what a source is asked ([what judges what](evaluator-tests.md#what-judges-the-random-comparisons)).
- **Where.** `crates/engine/src/preview_eval*.rs`, `dax_query.rs`, `preview.rs`, `preview_axis_codes.rs`.
- **Effort.** L (estimated). **Priority.** P1: 0.16.0 waits for it.
- **Done (2026-12-31, branch `claude/old-evaluator-leaves`).** Steps 2 to 6: the entries, the shortcuts over cells and over tables, the switch `BICRAFT_BATCH` and its counters are deleted. The evaluator that goes row by row, without a shortcut, is compiled for the tests alone, where it judges what the plan answers
  ([what left, with the sizes](batch-evaluation.md#what-left-with-the-evaluator), [who judges what](../dev/engine.md#the-judge-of-the-tests)). The three comparisons of what a source is asked have a bound of their own; `agree` of `preview_eval_cells_tests.rs` asks the judge.
- **Joined (2027-01-01, branch `claude/old-evaluator-joined`).** On the code of 0.16.3, with what its lots had added meanwhile. Three places of the programs still entered the former evaluator, and ask the plan: the days that the measures of the first rows read (`preview_eval_first_moved.rs`), a condition of a role judged value by
  value for a source (`values_in_by_plan`), and how deep the types of an expression are read.
- **Stays, on purpose.** `preview.rs` keeps the small compiler of measures that the visuals of columns alone go through.

### G958. Every page we have, drawn by both engines: what is left (2026-12-28, closed 2026-12-31)

- **What.** The version that answers by the plan by blocks alone has nothing to catch its mistakes ([G868](../gaps-open.md#g868-a-general-way-of-evaluating-by-blocks-2026-12-26)). What pages show, and not only what queries answer, is compared with the evaluator while there is one.
- **Done (2026-12-28, branch `claude/pages-both-ways`).** `testsupport/both_engines.rs` draws a report in two processes, one for each engine, and compares each visual of the snapshot whole, as opened, saved and opened again as a PBIP folder and a PBIX, refreshed, and after each kind of gesture of a reader and an author
  ([ci.md](../dev/checks.md#every-page-by-the-judge-too)). It is a test of the gate and a longer nightly one, over the reports of the repository (`pages_both_ways_tests`) and over DirectQuery tables of a fake PostgreSQL server (`direct_query_pages_tests.rs`).
  Run by hand besides: the 1,559 different sessions that the tests of `bicraft-engine` and `bicraft-engine-tests` draw, kept as they drew them (1,800 pages, 6,756 visuals, 25,594 gestures, 133,968 visuals compared), and 840 reports drawn from a seed (1,260 pages, 14,182 visuals, 36,822 gestures, 419,422 visuals compared).
- **Found in the plan, corrected.** A chart or a matrix of more than 20,000 combinations whose measure fails, or that its time or its memory stops, said "more than 20000 combinations of grouping values to evaluate" and nothing of the cause: DAX's error is now the visual's, as under that number, and a stop is told (`preview.rs`; `a_chart_past_the_cap_says_the_error_of_its_measure`).
- **No other fault of the plan.** Values or formats differ on 14 of these visuals, in five drawn reports, and there the evaluator is wrong, against itself: [G959](#g959-two-figures-of-the-engine-as-it-is-that-a-page-shows-wrong-2026-12-28-closed-2026-12-29). It also gives up what the plan answers: more than 20,000 combinations, the colours of a matrix of as many cells, the small lines of its totals.
- **Left.** The gestures inside a decomposition tree and key influencers, buttons and the reader's kept drills; real servers in place of the fake one; pages in Power BI Desktop. When the evaluator leaves the product, what these pages show has to be kept as values, or the evaluator kept in the tests as the reference. S to M (estimated).
- **Priority.** P3.
- **Done (2026-12-31, branch `claude/old-evaluator-leaves`).** The judge draws the pages beside the plan ([how](../dev/checks.md#every-page-by-the-judge-too)): `pages_both_ways_tests.rs` and `pages_drawn_tests.rs` are tests of the library, which alone holds it. New gestures: inside a decomposition tree (the highest and the lowest part, a member, two levels, closed, scrolled) and key influencers, the buttons of a page, the drills a reader keeps.
  No figure of the plan was wrong. Real servers are compared question by question ([G1005](../gaps-open.md)), and pages in Power BI Desktop with the maintainers' oracles.

### G1196. Telling what an expression depends on takes a part of the stack each time (2026-12-30, closed 2026-12-31)

- **What.** `Run::needs_x` and `Run::needs_t` (`crates/engine/src/preview_eval_batch_run.rs`) go through an expression by `walk`, which takes a part of 16 MiB where less than `LOW` is left. An evaluation that stays near the end of a part, because its limit of memory refuses it another, takes one for each expression it looks at, and gives it back at once.
- **Measured (Linux).** All that is left of the parts of the ring of `an_item_within_itself_ends_in_words`: 18,000 to 23,000 in its 2 s, none of them while it unwinds. An everyday question takes none.
- **Tried (2026-12-30), not kept.** To go on in another part where less than twice `LOW` is left: on Windows the item took 8 parts and the ring none, and none of 528 runs ended. But a thread that starts with 2 MiB then takes a part of 16 MiB for any question, and counts it in its limit of memory: `a_growing_column_reserves_what_it_takes` was refused on Linux.
- **To do.** One part for the whole of what an evaluation looks at there, or what an expression depends on kept with it. S (estimated).
- **Priority.** P3: time lost by a question that is refused anyway.
- **Done (2026-12-31, branch `claude/old-evaluator-leaves`).** `walk` goes on in the part it is in down to half of `LOW`, and takes another only past it: what looks at an expression needs far less room than what evaluates it. A hundred walks there took a hundred parts and take none (`a_walk_near_the_end_of_a_part_takes_none`). The ring of the measure above no longer ends there: refused its memory, it stops in 0.1 s.

### G258. Letters of the interface's languages (2026-12-22, closed 2027-01-01)

- **Gap.** No Japanese, Chinese, Korean or Thai font is bundled: on a system, or behind a server, without one, the interface in such a language falls back to English and names in it show boxes (the status line says what to do).
- **Done (2026-12-22).** The letters the bundled fonts lack come from the system's fonts on the desktop and from the server's in the browser (G43), so Japanese and Chinese are offered (`FOUND_FONT`, `crates/ui/src/i18n.rs`). Arabic, Hebrew, Persian and Urdu files are not offered before their text is reordered (G254).
- **Want.** A bundled subset per script, under its licence, with the letters the catalogue file uses (a few hundred kB), so that the interface never needs a font from elsewhere; the container image with a font of these scripts, or its page saying how to add one.
- **Effort.** S.
- **Closed (2027-01-01, branch `claude/letters-of-every-script`).** No Chinese, Japanese or Korean face is bundled, as the maintainers decided on 2026-12-31 (15 to 20 MB); Noto Sans Thai is, regular and bold (95 kB), whole as its marks need their layout tables, and the browser app has it from its server. How to add a font of the other scripts to the container image is in [the page of Kubernetes](../server/kubernetes.md#the-image). The languages of the interface that need a font still speak English without one, which the status line says. Test, seen failing without its change: `thai_needs_no_font_of_the_computer`.

### G540. Models of many objects: what is left (2026-12-24, closed 2027-01-01)

- **What.** A model of 400 tables, 5,000 measures and 6,000 visuals, one of 8,000 measures in a table and
  one of 1,600 small tables, through the everyday acts
  ([benchmarks-log.md](benchmarks-log.md#models-of-many-objects-2026-12-24)).
- **Done (2026-12-24).** What grew with the square of the objects:
  - a new PBIX: each metadata row read every row before it, each file of the backup every file's name;
  - an edited PBIX: the measures looked for a rename were searched one by one;
  - opening a PBIX looked each column's file up among all the files' names;
  - every edit searched the model once per table for field parameters;
  - the report's check, the best practices' report rules and each visual's evaluation searched the
    measures by reading them.
  A measure that several others read is evaluated once per filter context: measures that call the two before
  them were evaluated once per path, which doubles every one or two levels
  (`crates/engine/src/preview_eval_shared.rs`). `report.validate` reads no data when no chart shows labels.
- **Closed (2027-01-01, branch `claude/undo-merge-and-history`).** On the widest model (400 tables, 5,000 measures, 6,000 visuals):
  - an undo step keeps the measure, the table or the page its edit changed and shares the others
    (`crates/engine/src/history_parts.rs`): 17 steps of 17 are kept under 256 MiB, where there were 11;
  - the queries a partition mentions are looked up by name, whatever the number of tables (`names_in` in
    `crates/engine/src/datasrc.rs`);
  - the best practices take 3.9 s, 7.1 to 8.0 before (the same machine, two runs each): a pattern goes straight to the
    characters a match may start with (`First` in `crates/pbir/src/regex.rs`);
  - the Data pane draws the rows in view and a few around them, not the thousands a search leaves
    (`passed` in `crates/ui/src/panes.rs`).
  An edit still compares the whole model, without copying it: 0.26 to 0.34 s for a measure on that model, its checks
  included. That was measured and not reduced.
- **Not tried.** Windows and macOS; opening these files in Power BI Desktop.
- **Where.** `crates/engine/examples/wide_bench.rs`, `crates/engine/tests/model/wide_tests.rs` (names read,
  never a time), `crates/metadata/src/row_shape.rs`, `crates/abf/src/writer.rs`.

### G1229. Macros: what is left (2026-12-30, closed 2027-01-01)

- **What.** Record what one does and play it again on another report ([macros.md](../macros.md)), asked for by users of other tools.
- **Done (2026-12-30, branch `claude/macros-without-code`).** `macro.record`, `stop`, `list`, `get`, `check`, `run`, `save`, `edit`, `remove` (`crates/engine/src/macros.rs`; the file in `macro_file.rs`, the recorder in `macro_record.rs`, the player in `macro_run.rs`), the Macros window (`crates/ui/src/macros_dialog.rs`) with Record and Stop on the View tab and in the status bar, three macros given.
  Ten jobs recorded on one model are played on another, each undone in one step, the project saved again equal byte for byte to the one before (`ten_jobs_are_played_on_another_model_and_undone_whole`).
- **Done (2027-01-01, branch `claude/reuse-between-reports`).**
  - Names inside a hierarchy's levels, a pasted visual and the query expressions of a raw filter are asked for like the others (`names_inside_hierarchies_and_queries_are_asked`, `a_pasted_visual_asks_for_its_fields`). A paste and the fields chosen after it are one step.
  - The preview reads the rows of the file, as the run does (`a_preview_reads_the_rows_of_the_file`).
  - **Values** beside a step changes its title, size or colour in the window (`macro.edit {set}`; `the_values_of_a_step_are_changed`, `the_values_of_a_step_are_changed_in_the_window`).
- **Kept so.** Two visuals each given two changes in turn become two steps; a visual made and formatted, then another, stay as many steps as were recorded: what is played is the same. A picture read from a file while recording is left out, and said ([macros.md](../macros.md#limits)); pasted, it is kept.
- **Not tried.** Power BI Desktop on a report a macro changed (the commands are those of the buttons), a screen reader itself (the accessibility tree is read by the tests), Windows, macOS.
- **Priority.** P3.

### G1221. A visual taken into another report: what is left (2026-12-30, closed 2027-01-01)

- **What.** `visual.copy` and `visual.paste` moved a visual between two reports, but its fields stayed those of the first one: broken references to repair one by one, with the formatting that named them. One of BIcraft's own visuals came without its package.
- **Done (2026-12-30, branch `claude/visuals-inspiration`).** `visual.paste {fields}` and `visual.replace_fields` (`crates/engine/src/field_swap.rs`), `clip.fields` and `missing`, the package brought along, and the window **Choose the fields** (`crates/ui/src/fields_dialog.rs`), in the app and in the browser.
- **Done (2027-01-01, branch `claude/reuse-between-reports`).**
  - A level of a hierarchy, a group and a visual calculation are offered for replacement; the calculations follow the new names of their fields (`a_level_is_replaced_and_a_calculation_follows_the_new_names`, `a_column_becomes_a_level_and_a_group_a_column`).
  - A measure comes along with its formula and the measures it is made of, on request (`bring`, `crates/engine/src/measure_clip.rs`), and the window asks which columns it computes with (`a_measure_comes_along_with_its_formula`).
  - What the bookmarks keep of the visual follows, and its filters on the old fields go (`bookmarks_follow_and_old_values_are_said`).
  - The answer lists the colours given to a value of the old column (`values`), and the window says so.
  - A paste and its choice of fields are one undo step (`a_paste_and_the_choice_of_its_fields_are_one_step`).
- **Priority.** P3.

### G367. A highlight is hard to see in two of BIcraft's visuals in high contrast (2026-12-23)

- **Gap.** When another visual's selection highlights part of a mark, the visual draws the whole mark at 40 %
  and the highlighted part over it. In high contrast there is no transparency: the Bullet chart's whole bar and
  its highlighted part are both filled with the one ink, a thin edge between them, and a Sankey's link and its
  part are both outlines. Read in the code, not looked at in Power BI; BIcraft's renderer keeps the dimming.
- **Done elsewhere (G312).** The Marimekko, the calendar, the Waterfall+, the gauge and the Spec visual's bars draw
  the whole as an outline and its highlighted part inked (`inked(…, "empty")`).
- **Want.** The same in these two.
- **Where.** `valueBar` in `crates/engine/src/bvis/bullet.ts`, the links in `chart_pack/sankey.ts`, and their
  twins in `crates/render/src/`.
- **Effort.** S. **Priority.** P3.
- **Closed 2026-12-31, branch `claude/our-visuals-tell`.** Both draw the whole as an outline and its highlighted part filled, in the two drawers. Tests: `a_highlighted_part_is_told_from_the_whole_without_colour` (every visual
  that highlights a part), `both_drawers_mark_the_pairs_of_a_dumbbell_and_the_parts_of_a_bullet_alike`. High contrast in Power BI Desktop is in [G105](../gaps-open.md#g105-spec-visual-left-2026-11-23).

### G420. Values compared by exact text where two columns or a rule meet (2026-12-23)

Found while closing [G369](#g369-a-setting-written-with-another-spelling-of-its-value-is-not-found-2026-12-23).
Read in the code, not seen in a report.

- **Done (2026-12-28, branch `claude/wrong-answers-outside-measures`).** A value that a Sankey's columns, or an organization chart's two, spell in two
  ways is one node, whose flows add up: `Nord` and `NORD` were two, and the people under `NORD` had no manager. In BIcraft by the model's
  language, as a relationship takes the two (`join_spellings`, `crates/render/src/chart_pack.rs`); in Power BI, which does not tell a visual the
  language, whatever the case (`spellings.ts`, versions 1.4.14.0). These two alone have a value in two columns. Tests: `a_value_two_columns_spell_apart_is_one_node`,
  `the_packaged_visuals_run_under_node`. What a visual of Microsoft's draws for the two was not seen.
- **Gap.**
  - A value style's `equals` is exact on purpose ([value-styles.md](../formats/value-styles.md)), but its
    `ignore_case` folds as Unicode does for a chart's colours (`fold` in `crates/engine/src/value_styles.rs`)
    and as the engine does in the generated measure: `Ω` and `ω` are one in the first and two in the second in
    en-US.
  - Past the limit of values coloured one by one, a colour BIcraft wrote is known by its rule read on the
    spelling the report keeps: under another spelling it is taken for the author's and stays
    (`crates/engine/src/value_styles_apply.rs`, `owned`).
  - In Power BI, BIcraft's visuals match a saved name with the data's up to the case of ASCII letters
    (`respelled` in `crates/engine/src/chart_pack/kit.ts`), exact text first: in a Turkish model, a choice of
    `ILIK` whose value is filtered away ticks `ilik`.
- **Want.** One identity in each; for the last, a way for the visual to know the model's language.
- **Effort.** S each.
- **Closed 2026-12-31, branch `claude/our-visuals-tell`.** The three points. A rule that ignores the case takes two letters for one as DAX's `=` does, for a chart's colours as in the generated measure: `é` and `É` are one, and so are `Ω` and `ω`
  (`a_rule_that_ignores_the_case_colours_as_its_measure_does`). A colour BIcraft wrote is known again under another spelling (`a_colour_written_under_another_spelling_goes_with_the_others`). The model's language is written beside the
  four visuals that find a value by its name, in a setting no pane shows (`own_language.rs`), and they compare by it: `ILIK` ticks `ılık` in a Turkish model (`our_visuals_are_told_the_language_of_the_model`,
  `the_packaged_slicer_runs_under_node`). It goes with the edit that changes the report or the language, in its undo step. A report BIcraft has not edited since is compared as before.

### G1450. What a phone layout says otherwise was not drawn (2027-01-01, closed 2027-01-01)

- **What.** `visual.mobile_format` gives a text box words and sizes of its own on the phone, a button its size, one of BIcraft's visuals its title or its settings. They were saved, and the app, its phone view and the first page a server draws showed the computer's: the 36-point titles of the showcase reports lost
  most of their words on a phone (*128 people open the doors* was `128`), and the Inspiration report kept its long titles, cut. Only the format and the title of Power BI's visuals followed the phone.
- **Closed (2027-01-01, branch `claude/templates-in-their-fonts`).** The phone's entry of a visual in the snapshot is read by the same steps as the page's, and gives every field that differs (`page_json` of `crates/engine/src/snapshot.rs`); `phone_page::authored` draws them all. The measures that only the phone's words
  hold are evaluated with the page's (`bound_values::fields_shown`), and a visual whose phone layout names what a role hides keeps the page's words. Found with `titles_and_texts_have_their_room_on_a_page_and_on_a_phone`: 60 texts cut or lost on a phone, 3 after this correction; they were given room.
- **Not compared.** What the Power BI app draws on a phone.

### G841. The HTML viewer's page writes numbers with its browser's CLDR, the rest with CLDR 48 (2026-12-25, closed 2027-01-01)

- **What.** The page asks the browser (`Intl`) for a culture's separators; the desktop app, the images and the PDF follow CLDR 48 ([locales.md](../formats/locales.md)).
  CLDR 49 (October 2026) changed the thousands of Galician from a dot to a no-break space, so a recent browser shows `-1 234 567,25` where the app
  shows `-1.234.567,25`. Of 85 languages compared between the tags `release-48` and `release-49` of unicode-org/cldr, two changed a separator: Galician, and the French of
  Switzerland (thousands).
- **Done (2026-12-25, branch `claude/mac-eight`).** `format_strings_are_written_as_the_renderer_does` allows a browser of another CLDR release its own separator of thousands,
  and everything else must be the same; with CLDR 48 nothing may differ.
- **Left.** (1) Give the page BIcraft's separators, so that every browser writes the same. S. (2) Nothing to do: BIcraft's data stays that of CLDR 48, as Desktop writes (next point).
- **Asked of Power BI Desktop 2.161.851.0 (2026-12-28, [the session](../dev/desktop-session.md#done-on-2026-12-28)).** Galician `-1.234.567,25` and `01/03/2025`, the French of Switzerland `-1 234 567,25` and `01.03.2025`, as BIcraft's engine.
- **Where.** `crates/view/src/page.html` (`nf`), `crates/locale/src/data.rs`, `crates/engine/tests/report/viewer_templates_tests.rs`.
- **Effort.** S (estimated). **Priority.** P3.
- **Closed (2027-01-01, branch `claude/letters-of-every-script`).** The snapshot gives the page the marks of the model's culture (`model.number_marks`: decimal, thousands, percent), and the page writes with them whatever its browser would. `the_page_writes_amounts_in_every_culture` gives the page marks its browser does not have, and was seen failing with the page's own marks. `format_strings_are_written_as_the_renderer_does` no longer allows a browser its own separator; it was run with a Node of CLDR 48 only, not with CLDR 49.

### G821. The load of a table in several partitions: what is left (2026-12-25, closed 2027-01-01)

- **What.** `captures` of `engine-bench unseen` (10 M rows, three texts with a value for each row, 13 partitions) took 7.8 to 8.4 GB to load and save, the only
  one of its sixteen models near or past 8 GB. From the second partition on, each text was copied into an allocation of its own to be looked up beside the others, and what G806
  does for such texts was lost. A table refreshed by ranges is one of several partitions too.
- **Done (2026-12-25, branch `claude/nothing-refused`,
  [storage-engine.md](storage-engine.md#writing-large-tables-2026-12-01), *Partitions joined*).** The texts stay in their buffers and only the codes move.
  Load and save, two seeds drawn after the build (61931, 171061), 10 M rows, 4 threads, one run each by turns: `captures` 30.3 → 22.5 s and 32.2 → 23.3 s, 8.4 → 3.9 GB and 7.8 → 3.7;
  `claims` 13.1 → 10.5 s, 2.6 → 1.4 GB; `members` 24.1 → 21.4 s and 24.9 → 22.6, 4.6 → 4.1 GB and 4.4 → 4.1. `events` (13.8 → 14.3 s, 12.9 → 12.6) and `orders` (6.4 → 6.6), which have no such
  texts in their partitions, take what they did. On one processor `captures` goes from 83 to 66 s, `events` from 34 to 35. At 1 M rows `captures` 3.0 → 2.6 s and 1.1 → 0.6 GB, `claims` 3.6 → 3.3 s.
- **Checked.** `joined_parts_make_the_appended_column`: 2,400 drawn columns of up to eight parts, the same codes and values as appending each part; red with the codes not
  moved, with repeated texts taken as new, and with every text copied. The 30 questions of each file above have the same answers before and after.
  One file of `events` saved after the change, on one processor, was 80 KB smaller out of 423 MB, where the others differ by some tens of bytes; its answers were the same,
  and fourteen more saves of it and 120 of a smaller one did not do it again, with either build. The cause was not found.
- **Done (2027-01-01, branch `claude/large-files-written`).** The four points below. Values that come back from one partition to another, texts and numbers, are numbered together on every thread (`Together`, `crates/vertipaq/src/joined.rs`); a column of several partitions gets its dictionary once and its segments partition by partition (`partitions` of `encode_aside`), each read back;
  a range of a column kept by a refresh shares its texts and looks nothing up (`CodedColumn::range`). Joined, 3.2 M rows in eight partitions, 4 threads: numbers all different 0.29 s before, 0.06 now; names that come back 0.40 and 0.23; numbers that come back 0.10 both. A whole refresh by ranges was not timed.
- **What was left**, as written on 2026-12-25.
  - Texts that come back in another partition (a customer's name in the rows of each month) are still copied once each and looked up on one thread: numbering
    them together, as one partition's are (`Numbering`, `crates/vertipaq/src/growing.rs`), would do. M.
  - Numbers of many values are looked up one partition after the other, on one thread. S to M, with the point before.
  - A column of several partitions is encoded whole, for its dictionary and its statistics, then once more for the partitions, which are done side by side
    since 2026-12-26 (`split_partitions`, `crates/pbix/src/structural.rs`): the first segments are thrown away. S to M.
  - The rows a refresh by ranges keeps come back from the file as cells: they are copied (`CodedColumn::range`). S.
- **Not measured.** Windows, macOS, a refresh by ranges.
- **Where.** `crates/vertipaq/src/joined.rs`, `crates/engine/src/pbix_struct.rs` (`partitioned_data`, `ranges_data`).
- **Effort.** Given at each point (estimated). **Priority.** P3.

### G950. Blocks that say their checksum, and blocks read at once: to be opened in Desktop (2026-12-28, closed 2027-01-01)

- **Done** (branch `claude/cold-first`; [xpress9.md](../formats/xpress9.md) §6.1 and §7). Two things a writer may do within the format, in the chunks `Fast` compresses on their own (all those of a file of ours but Desktop's sizes under 1 MiB).
  - **Each block says the CRC-32 of its bytes** in the four match distances it starts with, which are free there. A range read of such a block gives an error rather than other bytes. The files do not grow (0.001 %).
  - **A block that would keep 13/16 of its bytes or more is written in codewords of eight bits** and decodes at 1.1 GB/s a thread instead of 0.25 to 0.4. The backups of three drawn models decode 1.3 to 1.8 times faster on four threads (1,391 → 1,749, 1,227 → 1,758, 1,018 → 1,819 MB/s).
  - The decoder of the other blocks takes fewer steps for a literal and a match: 5 to 17 % faster, files of any writer.
- **Measured** on BIcraft alone, 10 M rows, 4 threads, a file out of the cache, a new process, the median of three runs: three first questions (a card, a chart under a slicer, a list) of three models of seed 519673, drawn after the build, and of the register of satellite scenes (a file of
  1.5 GB). In seconds, all twelve added up; every answer is the same.

  | | First answers, before → after | The next question, of other columns |
  |---|---:|---:|
  | default | 4.07 → 3.90 | 1.31 → 0.96 |
  | `BICRAFT_CHECK_LATER=1` | 2.25 → 1.78 | 1.44 → 1.12 |
  | `read` ([G951](../gaps-open.md#g951-which-check-an-answer-waits-for-the-maintainers-choice-2026-12-28)) | 1.74 | 1.11 |
  | `known` | 1.62 | 1.08 |
  | `1`, the file the version before wrote | 2.15 | 1.36 |
  | `known`, that file | 2.02 | 1.36 |

  The highest peak of memory: 494 → 484 MB with files written now, 504 with those written before. The default reads 7.6 GB for these answers where the disk gives 2.5 GB a second: 3.1 of its 3.9 seconds. `read` reads 1.0 GB (0.4 s) and `known` 0.9 (0.35 s).
- **What it costs.** Files 4.4, 4.6 and 8.3 % larger on the three first, 2.1 to 6.6 % on these four. At 7/8 they would be by 1.3, 0.8 and 3.8, and decode 1.2 to 1.4 times faster: `EVEN_ABOVE` in `enc_lz77.rs` is the one number to change.
  A short text inside a block that is noise but for it is no longer compressed (`fast_mode_finds_matches_after_noise` allows for it).
- **Opened in Power BI Desktop 2.161.851.0 (Store, 2026-12-28): accepted.** The three files of [desktop-session.md](../dev/desktop-session.md), made by this version. No message in any of them.
  - The `.pbix` of 1,000,000 rows opened with its values; a measure added there and saved; refreshed with Home, Refresh (both partitions loaded again); saved, closed and opened again. The seven sums and counts over every column are BIcraft's after each step.
  - A table of ours added to the file Desktop saved (blocks of both programs): opened, the two cards equal, the same seven values.
  - The project opened on its `cache.abf`, its tables with values before any refresh.
  - Not done: publishing to the service (no sign-in).
- **What was asked.** The port of the ESE decoder reads both, and the format's own tables allow them; that is no proof. By hand, a file of over 4 MiB of data saved by this version:
  1. opened, its visuals compared; 2. a measure added in Desktop, saved, opened again in both; 3. refreshed there; 4. published to the service and opened;
  5. the same with a `cache.abf` of a project. If a block is refused, `says_sums` in `datamodel.rs` and `EVEN_FROM` turn each off alone.
  The files and the steps are made ready: [desktop-session.md](../dev/desktop-session.md) ([G966](gaps-done.md#g966-the-desktop-session-before-0160-2026-12-28-closed-2026-12-28)).
- **Done (2027-01-01, branch `claude/large-files-written`).** Chunks of every size `Fast` writes say the checksum of their bytes, those of 64 KiB too. `Exact` writes Desktop's own bytes, which say none, and `Balanced` is written by nothing of BIcraft's: both stay as they are.
- **Where.** `crates/xpress9/src/sums.rs`, `enc_lz77.rs` (`even_literals`, `start_with`), `dec_fast.rs`, `dec_ranges.rs` (`check_sums`).
- **Effort.** S for the trial (estimated). **Priority.** P3 for what is left: the trial before a release is done.

### G240. Sets of customers (2026-12-22, closed 2027-01-01)

- **Gap.** Sets of customers (new, returning, best, `RANKX`) are tables of values, not dictionary codes: 4 s to over 40 s, or refused.
- **Evidence.** Finding 8 of the [engine review of December 2026](design-engine-review-2026-12.md): its workload, load, places in the code and risks. BIcraft's own numbers.
- **Want.** The change that finding describes, with results identical to today's (last digits of doubles only where the review says so), checked against the general path.
- **Done (2026-12-22).** New, returning and over-an-amount customers and `RANKX(ALL(…))` stay dictionary codes, with one scan for all customers (new customers by year: 1.0–5.8 s, 9.2–47 s before; by month 3.9–10.9 s, no answer in 600 s before).
- **Done (2026-12-23).** `RANKX` over `ALLSELECTED` and of composite measures (`preview_eval_over.rs`, G238): 200,000 customers refused past 9 s → 0.52 s.
- **Done (2026-12-23, second step).** A per-customer `CALCULATE` whose filters are the same for
  every customer is one scan for all of them, whatever their form: `KEEPFILTERS`, conditions over
  several columns, periods, `FILTER` of another table, `TREATAS` (`alike_filter` in
  `preview_eval_manyrows.rs`). 200,000 customers over 2 M rows: 7.56 s → 0.11 s with `KEEPFILTERS`
  by year, refused past 9 s → 0.51 s for a condition over two columns, 0.19 s for last year's sales
  ([benchmarks-log.md](benchmarks-log.md#conditions-made-of-measures-functions-by-blocks-and-running-distinct-counts-2026-12-23)).
- **Left.** One whose filters read the customer's row
  (`FILTER(ALL(Sales[Qty]), Sales[Qty] > MOD(Customer[Id], 5))`: 1.32 s → 1.29 s), or, in a measure,
  a table the customer filters, takes the general path.
- **Effort.** L.
- **Closed 2027-01-01, branch `claude/timed-again`.** Asked again of the plan by blocks (1,000,000 rows, 100,000 customers, 2,000 products, 4 cores, caches emptied, release build without link-time optimisation): a condition that reads the customer's row, the customers for whom it passes, 36 ms in all (1,088 by the former evaluator); the same by year 279 ms, and 195 where the condition reads a table the customer filters (9.8 and 8.2 s). No path of its own is needed.

### G849. A measure under `FILTER` of the facts is evaluated member by member of a large dimension (2026-12-26, closed 2027-01-01)

- **What.** Seen while measuring G848, not corrected. `SUMMARIZECOLUMNS('User'[Label], "d", CALCULATE(COUNTROWS(Events), FILTER(Events, Events[Duration] > 600)))` over 500,000 members takes 2.6 s on 1 M rows (4 threads), whatever
  the condition; `COUNTROWS(FILTER(Events, …))`, the same condition as a filter of `CALCULATE` without `FILTER`, and `SUMX` of an `IF` take 0.08 to 0.13 s. The trace has one request answered by a scan, then as many
  answered by the cache as there are members: the scan is made once, its values are looked up through a filter context made for each member.
- **Left.** Read the values of all the members from the one grouped scan, as the other writings do. S to M.
- **Where.** `crates/engine/src/preview_eval_factrows.rs`, `preview_eval_cells.rs` (from the trace, not from a profile).
- **Effort.** S to M (estimated). **Priority.** P2.
- **Closed 2027-01-01, branch `claude/timed-again`.** Asked again of the plan by blocks (1,000,000 rows, 100,000 customers, 2,000 products, 4 cores, caches emptied, release build without link-time optimisation): a count under `FILTER(Sales, …)` for each customer takes 9.8 ms, as `COUNTROWS(FILTER(…))`, for 7.2 as a plain condition; 811 by the former evaluator. The condition is one of the scan.

### G805. Ranks among kept members, and the members ahead, compared one by one (2026-12-25, closed 2027-01-01)

- **What.** `RANKX(FILTER(ALL(Country[Name]), NOT ISBLANK([High])), [High])` asked for the condition one member after the other in each cell; a rank
  by `COUNTROWS(FILTER(ALL(…), [Sales] > me)) + 1` and a cumulated sum by `SUMX(FILTER(ALL(…), [Sales] >= me), [Sales])` compared every
  member with every cell: 3.6 to 4.3 s over 5,000 members, refused past the time allowed over 20,000.
- **Done (2026-12-25).** The condition is computed over the members at once, also when a variable holds the table; the members ahead are read off one
  sorted list ([storage-engine.md](storage-engine.md#members-ahead-of-the-cells-preview_eval_aheadrs-2026-12-25-g805)).
- **Checked.** Against the general evaluator: `ranks_among_kept_members_answer_as_the_general_evaluator`, and the shapes of
  `preview_eval_upto_tests.rs`.
- **Figures.** In the same page.
- **Left.**
  - A list that the cell changes (`VALUES`, `CALCULATETABLE(VALUES(…), ALLSELECTED())`) is still made for each cell. S to M.
  - `AVERAGEX`, `MINX` and `MAXX` of the members ahead, two comparisons with values of the cell, a value added that names a variable. S each.
- **Where.** `crates/engine/src/preview_eval_ahead.rs`, `preview_eval_over.rs`.
- **Effort.** Given at each point. **Priority.** P3.
- **Closed 2027-01-01, branch `claude/timed-again`.** Asked again of the plan by blocks: averages, least and greatest of the members ahead and two comparisons take 2 to 12 ms over 2,000 and 9,000 products. Three shapes still grew as the square of the members, and are corrected (`preview_eval_batch_kinds.rs`), 9,000 products: a list that depends on the cell by its family, 172 → 10 ms and, under `ALLSELECTED()`, 1,900 → 31; `SUMX(…, [Sum] - me)`, 3,500 → 6 ms; a customer among those of the city, 100,000 customers, 264 → 91. Tests: `members_ahead_in_a_few_kinds_of_cells_are_not_paired`, `members_among_the_others_are_not_paired`, and 2,400 more random questions.

### G760. Measures over the days of other periods: what is left (2026-12-24, closed 2027-01-01)

- **What works.** `TOTALYTD`, `SAMEPERIODLASTYEAR`, `DATEADD`, `PARALLELPERIOD`, moving averages (`DATESINPERIOD`, `DATESBETWEEN`), opening and
  closing balances, `LASTNONBLANK` of a stock, one over another and growths between them, by day, week or month and by
  other columns, are computed from one scan by day for all the cells
  ([storage-engine.md](storage-engine.md#periods-in-one-pass-preview_eval_periodsrs-2026-12-24-g760)). It is the part of cause 13 of
  [G490](../gaps-open.md#g490-the-engine-on-data-it-was-not-tuned-for-2026-12-23) left for rolling periods, and of cause 6 of
  [G686](../gaps-open.md#g686-the-slowest-questions-of-unseen-data-what-costs-them-2026-12-24).
- **Checked.** Against the general evaluator: random measures over other days (`measures_over_other_days_answer_as_the_general_evaluator`), windows over
  a whole calendar (`windows_that_slide_over_a_whole_calendar_are_the_evaluators`), and the drawn questions of dates
  (`cargo xtask engine-bench unseen answers`). The bench asks the same questions of other engines (`cargo xtask open-bench all --parts
  unseen --dates`).
- **Left.**
  - Done since: sums of doubles are exact ([G772](../gaps-open.md#g772-sums-of-doubles-what-is-left-2026-12-24)), so the months are added up from the days.
  - **Hundreds of thousands of cells** (every day of some years by 300 brands): most of the time is the cells, one after another on one thread,
    of which a visual shows the first 502 rows. Computing the first days alone would miss an error of a later cell, which the
    general evaluator reports; computing the cells on several threads would not. M.
  - **To be timed again with the plan by blocks**, where a period is a list of days read in one scan ([Dates](batch-evaluation.md#dates)); cell by cell before it: a calendar of the model and the week functions, a period inside `KEEPFILTERS`, `FILTER` conditions on
    dates but for the running total, `LASTNONBLANKVALUE`, a grouping column of another table that filters the calendar, dates before 1900, a
    measure with `IF` or an iterator under the period. S each.
  - `TOPN` ordered by a value makes the row of every group when a measure is composed.
  - Windows, macOS, the browser and Power BI Desktop were not tried.
- **Corrected: a stock counted once for each day that leads to it (2026-12-25, closed 2026-12-26).** `CALCULATE(SUM(Stock[Level]), DATESINPERIOD(Cal[Date], MAX(Cal[Date]), -56, DAY))` by `Cal[Date]` gave 10 where the
  general evaluator gives 5 (`BICRAFT_FUZZ_SEED=7100063 BICRAFT_FUZZ_CASES=8`). This entry blamed facts dated outside the calendar: they have no part in it. **What it needs**, all together: a relationship that filters both ways
  (sales and products), so that a second fact reaches the calendar through it alone (the direct relationship of the stock to the calendar is inactive, or absent), a product sold on several days of the window, a visual of
  eight cells or more, by day, month or year, and an exact sum over `DATESINPERIOD` or `DATESBETWEEN` alone in a `CALCULATE`. The path is `span_node` (`preview_eval_spans.rs`), and the correction that of
  [G730](gaps-done.md#g730-the-measures-of-a-page-what-is-left-2026-12-24-closed-2026-12-31) for a many-to-many calendar: a row that several dates lead to is left to the evaluator. Without it the seed fails again. 0.14.0 has no such path;
  **0.15.0 has the fault**, 0.15.1 does not. Test: `a_window_adds_a_stock_of_products_sold_on_several_days_once`. Windows by month, quarter and year go through the same function; the periods of this gap, balances, running
  totals, the last day with rows and `USERELATIONSHIP` asked already whether a row has one day. Facts before and after the calendar, holes, blank dates, dates on several rows of a many-to-many calendar and two-way
  relationships are drawn since by `facts_outside_the_calendar_answer_as_the_general_evaluator`, which finds the fault on 0.15.0's code in its first 240 questions, and none on this tree.
- **Corrected (2026-12-26): two answers of the blank day**, found by that comparison.
  - Under a role that keeps some years (`Cal[Year] = 2021`), `CALCULATE([Units], FILTER(ALL(Cal[Date]), Cal[Date] <= MAX(Cal[Date])), USERELATIONSHIP(Sales[Ship], Cal[Date]))` added the sales shipped on a day the calendar
    does not have: the role hides the row they belong to, so `ALL` does not give its blank (`every_place`, `preview_eval_upto.rs`). Test: `a_running_total_leaves_out_the_day_a_role_hides`.
  - Where a row of the calendar has no date (one related by a number, or many-to-many), `FIRSTNONBLANK(Cal[Date], CALCULATE(COUNTROWS(Stock)))` by month found on it the stocks whose day the calendar does not have
    (`days_tell_rows`, `preview_eval_periods.rs`, as [G858](gaps-done.md#g858-the-first-or-last-day-with-rows-is-looked-for-on-the-calendar-rows-of-other-cells-2026-12-26-closed-2026-12-26)). Test:
    `a_row_without_a_date_has_not_the_stocks_of_no_day`. 0.15.0 and 0.15.1 have it (tried); the first came after 0.15.0, with G804 (tried).
- **Found on the way, not corrected.**
  - An error in a query variable read by a `TOPN` alone does not name it: `the result of a Currency operation is too large or too small`, where
    the general evaluator says `VAR core: …`. There before (`topn::Lazy`).
  - `every_fast_path_answers_as_the_general_evaluator` with `BICRAFT_FUZZ_SEED=91068` runs for more than 18 minutes: a `FILTER` whose condition
    is a measure with `ALLSELECTED`, evaluated for each row of each cell by the general code (`outer_on`, `project`). The test has no
    limit of time; the product has.
- **Effort.** M for the first two. **Priority.** P3.
- **Closed 2027-01-01, branch `claude/timed-again`.** Asked again of the plan by blocks (1,000,000 rows, 100,000 customers, 2,000 products, 4 cores, caches emptied, release build without link-time optimisation): hundreds of thousands of cells, one cell a day and a store (548,000), 0.13 s, of which the cells themselves are nearly all; 4.5 million over 41 years 1.5 s. A period inside `KEEPFILTERS`, an `IF` and an iterator under a period, limits on dates and `LASTNONBLANKVALUE` by month take 1 to 5 ms, 9 to 13 over 41 years. A period is now two ends and not its days: 43 → 9 ms for the year to date of 15,000 days. The drawn question that ran for 18 minutes (`BICRAFT_FUZZ_SEED=91068`) passes in 9 seconds with its whole test. Not tried, as the other speed work: Windows, macOS and the browser; what Desktop answers is compared in the entries of its sessions.

### G915. Two kinds of question are faster over codes that are not compressed (2026-12-27, closed 2027-01-01)

- **What.** Until [G904](gaps-done.md#g904-a-table-read-back-from-the-folder-of-kept-tables-is-larger-and-slower-than-the-same-one-loaded-2026-12-26-closed-2026-12-27) closed, a table written to the folder of kept tables, or read back from it, had one code of four bytes a row in memory. Its
  questions were slower as a whole, on about twice the memory, but not all of them: measured by turns on 10 M rows (release build without link-time optimisation, 4 cores, eight rounds, medians), a `SUMX` over a `FILTER` of the facts on a column of numbers, by
  year, takes 18 ms over the codes unpacked and 22 to 23 over them compressed (`SUMX(FILTER(Timesheets, [Cost] > 0), [Hours])`); a sum with subtotals by a column of the facts and one of a dimension
  (`ROLLUPADDISSUBTOTAL`) 11.3 and 12.6. A table just loaded, or a `.pbix`, was always at the second figure: it is not a loss of the compressed form, but the time still to be gained there.
- **Left.** Read those two shapes from the compressed segments as fast as from the flat codes. Where the time goes was not looked for.
- **Effort.** S to M (estimated). **Priority.** P3.
- **Closed 2027-01-01, branch `claude/timed-again`.** Asked again of the plan by blocks at 10,000,000 rows over compressed codes: the `SUMX` over the filtered facts takes 7 ms, where this entry had 22 over them and 18 over flat ones; the sum with subtotals 5.1 ms, as the same without subtotals (4.9). Not the same data, and flat codes were not timed beside them again: what was to be gained is under the time of one frame.

### G1058. The plan by blocks scans the facts more often than the evaluator for a sum beside its periods (2026-12-28, closed 2027-01-01)

- **What.** Of questions whose answers are the same, some read the facts more often than the evaluator that leaves. Counted by the tests of the evaluator run by the plan, on small synthetic models (3,000 to 6,000 sales, two years of days), scans of the facts for one question:

  | Question, by month | Evaluator | Plan |
  |---|---:|---:|
  | `SUM(Sale[Units]) / 1000` beside its running total, `FILTER(ALL(Cal), Cal[Day] <= last)` | 1 | 17 |
  | A sum under `Sale[Kind] = 1`, beside the same a year before | 1 | 2 |
  | The difference of two kinds, and its change since the month before | 2 | 4 |
  | A sum by day and its year to date, under a slicer of one month | 1 | 2 |
  | One sum under `Sale[Kind] = 1`, another under `= 2`, by year | 1 | 2 |
  | `COUNTROWS` beside the `SUM` of a column without a blank | 1 | 2 |

  Two more: the days of the last two months until yesterday, less the same for the month before, take 36 requests for 24 months (under 20 before); and `COUNTROWS(CALCULATETABLE(SUMMARIZECOLUMNS(key, "n", [m]), year = 2022))` is not answered by the aggregations the session made.
- **Measured (2026-12-29, branch `claude/periods-one-scan`)**: 56 questions (eight shapes, by day, month and product, with a slicer and without) on synthetic sales in the order of their days and in none, and on public flights; release builds by turns, 4 cores, caches emptied. Before the work, one line of 392 was slower than 0.15.2 (af10cd9cb)
  by a tenth and 50 ms, so for 0.16.0: the difference of two kinds and its change, by month under a year, 100 M rows, 166 → 225 ms. The 17 readings came from the size at which the tests cut a join (2,048 rows; 16 million in the product, which read twice).
- **Done.** One scan holds what a visual shows of one aggregation: over the days of the cells and over others, under conditions on a column or two ([rules](batch-evaluation.md#periods-beside-a-number)). No line is slower than 0.15.2 by that much any more, and every answer is the same in the four builds. All 56 questions together, ms:

  | Rows | 0.15.2 | former | plan before | now | Readings, in that order | Questions read once, of 56 |
  |---|---:|---:|---:|---:|---:|---:|
  | 1 M, mixed | 2,172 | 337 | 444 | **376** | 142 / 93 / 124 / **88** | 6 → 38 |
  | 1 M, ordered | 2,097 | 310 | 394 | **336** | 142 / 110 / 124 / **88** | 6 → 38 |
  | 10 M, mixed | 3,183 | 806 | 1,000 | **770** | 142 / 93 / 124 / **78** | 6 → 44 |
  | 10 M, ordered | 2,904 | 631 | 724 | **600** | 142 / 110 / 124 / **78** | 6 → 44 |
  | 100 M, mixed | 14,827 | 5,348 | 6,543 | **4,728** | 141 / 93 / 124 / **78** | 6 → 44 |
  | 100 M, ordered | 11,018 | 3,449 | 3,609 | **2,818** | 141 / 110 / 124 / **78** | 6 → 44 |
  | flights, 0.3 M | 140 | 115 | 141 | **122** | 127 / 79 / 122 / **85** | 6 → 38 |

  By line, ms and readings:

  | Shown, 100 M rows in no order | 0.15.2 | former | plan before | now |
  |---|---:|---:|---:|---:|
  | `SUM / 1000` beside its running total, by month | 140 (4) | 38 (1) | 80 (2) | 42 (1) |
  | A sum under one kind beside the year before, by month | 111 (2) | 50 (1) | 98 (2) | 52 (1) |
  | The difference of two kinds and its change, by month | 168 (3) | 117 (2) | 217 (4) | 63 (1) |
  | The same under a slicer of a year | 154 (3) | 114 (2) | 206 (4) | 64 (1) |
  | A sum and its year to date, by day, under a slicer of a month | 78 (2) | 77 (2) | 81 (2) | 48 (1) |
  | Two sums, a kind each, by month | 59 (1) | 53 (1) | 102 (2) | 51 (1) |
  | `COUNTROWS` beside a sum, by month | 72 (2) | 38 (1) | 67 (2) | 36 (1) |
  | A sum, the year before, to date, a share, by month under a year | 208 (5) | 89 (2) | 82 (2) | 73 (1) |
  | A decimal sum, running, to date, by month under a year | 301 (4) | 88 (1) | 143 (2) | 107 (1) |

  An expression of aggregations under `FILTER(ALL(Cal), Cal[Day] <= last)` no longer pairs the cells with the rows of the calendar: `SUM / 1000` and its running total by day, 1 M rows, 39 → 5 ms. The tests of `preview_eval_one_scan_tests.rs` and `a_running_total_and_its_months_share_a_scan` ask the plan itself.
- **Left.**
  - By product (5,000) over five years, a group for each product and day is too many: 2 to 4 readings, as the former evaluator. Days put together where no value tells them apart (this year, last year) would make one. M (estimated).
  - By day, a year to date takes 3 to 4 ms more than 0.15.2 in one reading: the cells, not the rows.
  - A card (one `ROW`) shares its days, not its conditions; the cells of a grouping inside another's share neither.
  - Not looked at: the days of the last two months until yesterday, less the same for the month before (36 requests), and the counts of a grouping that the session's aggregations do not answer.
- **Priority.** P3: what is left is no slower than 0.15.2 by more than a few ms.
- **Closed 2027-01-01, branch `claude/timed-again`.** Asked again. By product, this year to date beside last year's, 15 ms at 10,000,000 rows for 13 by the former evaluator, and 4 at 1,000,000; by day a year to date takes 2.8 ms (6 before: a period is two ends now, not its days), for 2.6; three values of a card 5 ms at 10,000,000 rows for 3.5. One reading for the days of two years by product would spare some 5 ms at that size: not worth a way of its own.

### G1259. What the lots of types, exact decimals and matrix totals still take longer for (2026-12-30, closed 2027-01-01)

- **What.** The lots `one-type-per-expression`, `decimals-and-counts` and `table-measures` joined on the code of 0.16.2 (branch `claude/types-of-an-expression-016`), beside that code before them, by turns, 1,000,000 rows, twelve models of seed 687104, medians of 21 runs on 4 threads and 7 on one.
  - The product of two columns with the totals of a matrix: `claims` 14.9 → 17.1 ms (one thread 30.3 → 36.2), `sensors` 13.1 → 14.6. On the six other models from 0.62 to 1.07 times.
  - The product and a count together: `sensors` on one thread 48.2 → 58.9 ms, `orders` 18.6 → 21.8, `claims` 35.4 → 39.7.
  - The last value of each group, `MAXX(TOPN(1, …), …)`: `ledger` 21.0 → 24.6 ms on 4 threads, level on one.
- **Asked again on 2026-12-31** (lot `types-joined-0162`, beside `day-0162` at d2bfca43, 1,000,000 rows, twelve models of seed 16313782 drawn after the builds, by turns). A level of nearly as many cells as there are rows is no longer kept for the coarser ones: subtotals of several hundred thousand groups, 5 to 10 % slower before that, take 38.5 s for 40.7 in all on 4 threads.
  Still over: the least of a choice of two types by a key, 397 → 412 ms in all on 4 threads and 839 → 919 on one, each value being given the type of its expression; those subtotals on `survey` on one thread, 3.49 → 3.71 s in nine rounds, where another run had 3.72 → 3.66.
- **Why.** Not profiled. A sum of decimal numbers of the store has no exact parts to give a coarser level, so each level is read as before: what is added is telling what a level depends on.
- **Not measured.** The real sets (their site is out of reach of the session's network), 10 and 100 million rows, the 180 visuals of the twelve businesses again.
- **Where.** `Run::beside_finer`, `Run::told_of` (`crates/engine/src/preview_eval_batch_finer.rs`), `Run::end_of_first` (`preview_eval_batch_ordered.rs`).
- **Effort.** S (estimated). **Priority.** P3: one to eleven milliseconds a visual.
- **Closed 2027-01-01, branch `claude/timed-again`.** Asked again at 10,000,000 rows: products with the totals of a matrix 60 ms, for 56 by the former evaluator; a product and a count together 63 for 62; the last value of each group 144 ms for 2,722. At 1,000,000 rows 7 to 8 ms. What was up to a fifth is 2 to 7 %, and no cause stands out.

### G982. What the plan by blocks still does slower than the engine as it is, asked of the bench and of the tests (2026-12-28, closed 2027-01-01)

- **What.** Every question of the bench's seventeen drawn models (seed 774013, 1 million rows, 510 questions, 4 virtual cores, caches emptied, median of five rounds) and every question of the library's own tests, asked of both engines by turns.
  A line counts where the plan takes over 5 ms and over 1.5 times as long. No answer differed and none was refused.
- **Done (branch `claude/plan-loose-ends`).** 48 lines of 510, then 37; all the questions together 12.5 s, then 3.6; the engine as it is, 1.7.
  - **A total that runs until a day.** `FILTER(ALLSELECTED(Calendar[Day]), Calendar[Day] <= MAX(Calendar[Day]))` was a list of every pair of a day shown and a day: 4,662 → 12 ms, 3,560 → 10 and 119 → 3.3 on three models (7, 6 and 2.6 by the engine as it is).
    It is the values selected and a comparison now, as with `ALL` (`among_selected`).
  - **The same among the rows of a table**, `FILTER(ALL(Calendar), …)` or `FILTER(ALLSELECTED(Calendar), …)`, where one aggregation is calculated and the table leads to no other: 5 lines of 5 to 140 ms, none of them slower now (`rows_by_column`).
  - Measures one in another ([G957](gaps-done.md#g957-measures-that-read-the-one-before-twice-nested-take-two-seconds-by-blocks-2026-12-28-closed-2026-12-29)) and cells that are only counted ([G963](gaps-done.md#g963-counting-the-members-that-a-filtered-grouping-keeps-is-slower-by-the-plan-by-blocks-2026-12-28-closed-2026-12-28)).
- **Left of the bench, by cause.**
  - Done since: first rows by two or three columns, 29 of the 37 lines, are made from the first values ([G992](../gaps-open.md#g992-the-first-rows-of-a-large-grouping-with-the-plan-by-blocks-what-is-left-2026-12-28)).
  - The last 28 days of each day (`DATESINPERIOD`): 3 lines, 13 to 16 ms against 6 to 7.
  - The other five are within 6 ms: a year to date, the last day with rows, a distinct count by month, two totals until a day.
- **Left of the tests** (small models, a build with checks, so ratios and no times to quote). 411 lines, before the form `ALLSELECTED(table)` was corrected. By size of what is lost: conditions on texts made from numbers, row filters of roles over large tables, `RANKX` under roles, an iterator with a variable and `RELATED`, a distinct count over a window of 40 days, chains of
  thousands of operators (nobody writes them). None was looked into. `BICRAFT_SLOWER=FILE cargo test -p bicraft-engine --lib` lists them again; tests that count what is read fail then.
- **Priority.** P2: before the plan answers alone. M (estimated).
- **Closed 2027-01-01, branch `claude/timed-again`.** Asked again. The bench's 510 questions (seed 7740613, drawn that day, 1,000,000 rows, 4 virtual cores, caches emptied, medians of three): no answer differs, none is refused, 2.0 s in all for 1.9 by the former evaluator, the slowest 59 ms. Eight lines are over 5 ms and 1.5 times as long: one through a bridge, now in [G746](../gaps-open.md#g746-the-first-rows-of-many-groups-what-is-left-2026-12-24), the others 6 to 22 ms. The last 28 days of each day are no longer among them (20 → 12.7 ms, then no day written). The questions of the tests, 1,467 tests: 736 lines with the small sizes that tests are built with; with the sizes that ship, over the first 830 tests, 116 lines, all within 0.1 s of the other but one drawn question that several threads ask under little memory (10 to 17 s). `BICRAFT_SLOWER=FILE` compares nothing unless `BICRAFT_BATCH=0` is set, since the plan answers by default.
