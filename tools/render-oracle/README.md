# Render oracle

Compares `bicraft-cli render` with Power BI Desktop's own rendering, per visual, on synthetic
reports covering each visual family (and, locally only, on real reports). Method, metrics and
limits: `docs/dev/render.md`. The scripts named here (`capture.ps1` and the `.mjs` files) are in
`oracles/render-oracle`, where the commands below are run from; the maintainers keep them
(`docs/dev/interoperability.md`). The floors are in this folder.

```powershell
$w = "$env:TEMP\oracle-reports\render"   # any work folder outside the repository
cargo xtask oracle-gen synth $w\synth.pbix $w\cmds.json $w\layout.json
bicraft-cli run --file $w\cmds.json
Test-Path $w\synth.pbix    # capture.ps1 refuses a missing file, but check before taking the lock
bicraft-cli render $w\synth.pbix --out $w\ours --lang fr-FR --text-json
if (-not $env:BICRAFT_LOCKS_DIR) { $env:BICRAFT_LOCKS_DIR = "$env:LOCALAPPDATA\bicraft\locks" }
mkdir $env:BICRAFT_LOCKS_DIR\desktop  # one Desktop at a time; wait while the priority lock exists
.\capture.ps1 -File $w\synth.pbix -Out $w\desktop -Pages Cards,Columns,Lines,Parts,Tables,Stress,Labels,Combo,Axes
rmdir $env:BICRAFT_LOCKS_DIR\desktop
cargo xtask render-compare $w\desktop $w\ours $w\layout.json --diff $w\diff
```

`capture.ps1` needs no screen: Desktop's report view is a WebView2 page, opened with its DevTools
port (`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`, set for that process only) and sRGB colour output;
`capture.mjs` (Node 22+) clicks each page tab and captures the report canvas, and writes
`NN-<page>.json` beside each PNG: every text node's computed font family, size, weight, colour,
box, `scale` (screen pixels per CSS pixel of its font size) and `vis` (false for visually hidden
accessibility text). Pass several pages as one PowerShell array (`-Command "& .\capture.ps1 …
-Pages A,B"`); with `powershell -File` the list arrives as one string. `capture.ps1` refuses a
missing or empty report file and closes the Desktop it started when the window never appears.

`cargo xtask render-compare DESKTOP_DIR OURS_DIR LAYOUT.json` prints a per-visual table (sim, ink,
SSIM, ΔE00, matched texts with the missing / extra / different ones) and a per-family summary;
`--json` prints the same as JSON, `--diff DIR` writes Desktop | BIcraft | difference crops,
`--min-sim X` and `--floors FILE` return non-zero below the thresholds. The text check runs when
both folders have the `NN-<page>.json` files (`bicraft-cli render --text-json` writes ours).

`cargo xtask oracle-gen uilang OUT.pbix CMDS.json LAYOUT.json [CULTURE]` writes the UI-language report
(M10.2: auto titles, aggregation names, (Blank), Total, empty visuals, formats; pages
Titles,Aggs,Blanks,Empty,Formats); run it for en-US and fr-FR and capture both under one Desktop
UI language (`docs/dev/view-snapshot.md`, "UI language").

The generators are `cargo xtask oracle-gen <set>` (xtask/src/oracles; each file's header has its
steps). They only write `bicraft-cli run` command and layout JSON:

- `synth OUT.pbix CMDS.json LAYOUT.json`: the report above, one page per visual family.
- `grids OUT.pbix CMDS.json LAYOUT.json`: the tables and matrices report (scroll thumbs at
  several row counts and heights, grids wider than the visual, matrix `subTotals` options), in
  one `bicraft-cli run` like `synth`.
- `expand DIR` / `kpis DIR` (two runs, as `parts`): expanded matrices (the `expansionStates`,
  `active` flags and per-level `subTotals` Desktop saves; pages ExpandA,ExpandB,ExpandC) and
  KPI display units per format string and magnitude (pages KpiA,KpiB,KpiC,KpiD); render both
  with `{"ui_language": "fr-FR"}`. The patch step also writes `$visual` keys (`expansionStates`)
  and `$active` / `$activeAt` projection flags.
- `parts DIR` / `slicers DIR`: the pie / donut / gauge / card / KPI / funnel / treemap report and
  the slicer report (one page per slicer mode family). Two runs: `bicraft-cli run --file
  DIR\cmds1.json` writes a project, `cargo xtask oracle-gen parts DIR patch` writes the visual
  objects into its PBIR (new-card objects in the `default` state), `bicraft-cli run --file
  DIR\cmds2.json` writes the report.
- `states DIR`, then `states DIR check [CAPTURE_DIR]`: whether Desktop applies the formatting of
  stateful objects (docs/formats/visual-options.md, "State selectors").

- `viscalc OUT.pbix CMDS.json LAYOUT.json`: visual-calculation resets and axes (G71): three
  matrices (two row levels, one column level) holding `RANK` and `ROWNUMBER` under a reset,
  `RUNNINGSUM` and `MOVINGAVERAGE` with relative resets over `ROWS COLUMNS`, `COLLAPSE` and
  `EXPAND` over `ROWS COLUMNS` (page Resets), and two matrices with a hidden row and a hidden
  column grouping field (page Hidden). The engine's verdict for each calculation came from
  `oracles/interaction-oracle/replay.ps1 -Queries FILE` (a JSON array of query texts) against the
  opened report's engine ([dax-oracle.md](../../docs/dev/dax-oracle.md), "Visual calculations").
- `charts OUT.pbix CMDS.json LAYOUT.json`: column charts without axes at six sizes (page Bare),
  sparklines on a date and a text axis, as lines and columns (Spark), a calculation group over
  sparklines (CalcGroup), 60 and 100 sparkline points (Checks), and visual calculations in error,
  with a legend and a second value (Calcs); in one `bicraft-cli run` like `synth`.
  `node geometry.mjs PORT OUT.json PAGE...` (Desktop started as `capture.ps1` starts it) clicks each
  page tab and writes, per visual, its box, its text and its SVG shapes with their boxes, fills
  and path data: the plot edges, column widths and sparkline points of docs/dev/render.md and
  docs/formats/sparklines.md were read from it.

- `settle OUT.pbip CMDS.json LAYOUT.json`: visual calculations under a visual sorted by a measure
  or by its grouping column (page Sorted), `ORDERBY` of a column with a sort-by column and two
  grouping columns sorted by the second (SortBy), 1,200 rows sorted by a measure (RowLimit),
  `LOOKUP`/`LOOKUPWITHTOTALS` on an expanded matrix (Lookup), and two queries over Power Query's
  shared environment (Consts, Params: the connector constants and parameter types). A project:
  open it in Desktop, refresh (the ribbon's Refresh button through UI Automation), then
  `node cells.mjs PORT OUT.json PAGE...` (Desktop started as `capture.ps1` starts it) clicks each
  page tab and writes, per visual, the cells of its grid row by row (`[role=row]`), else its
  text, and the computed style of its first text nodes (titles). Read in
  docs/formats/visual-calculations.md, docs/formats/hiveserver2.md and docs/formats/pbip.md.

- `fluent2 OUT.pbix CMDS.json LAYOUT.json`: one page (Fluent) of a column chart, a line chart,
  a card, a column chart of eight series with a legend, a table, a list slicer and a text box,
  in a report naming Desktop's new-report base theme `Fluent2-CY26SU11` without its file (as
  `report.new` writes it); in one `bicraft-cli run` like `synth`. Capture it, then
  `node frames.mjs PORT OUT.json PAGE...` (Desktop started as `capture.ps1` starts it) clicks each
  page tab and writes, per visual container, the computed frame (background, border, corner
  radius, shadow, padding) of the container and of its descendants that draw one, with the page
  canvas's background. Read in docs/dev/render.md, "Fluent 2 base theme".
- `fluentparts DIR` (two runs, as `parts`): on the same base theme, line charts per
  `lineStyles.lineChartType` (Lines), tables (Tables), list slicers in multi select, single
  select and with "Select all" (Slicers), with a selection (Picked, Radio), and a table of 90
  words sorted by the word (Sort; `fluent2_parts::WORDS`). Read the shapes with `geometry.mjs`,
  the faces with `node fonts.mjs PORT OUT.json PAGE...` (each text element's computed font and
  the platform faces DevTools reports), and export the Sort table with `node export.mjs PORT
  Sort 0` (it opens the visual's More options menu and picks Export data; save the file from the
  dialog). Read in docs/dev/render.md, "Line shapes, tables and slicers", and
  docs/formats/export-data.md, "Text order".
- `fluentchecks DIR` (two runs, as `parts`; also writes `DIR\queries.json`): visuals whose title
  is off with a subtitle and divider on (Titles), line widths (Widths), tables and matrices with
  visual-level filters and titles (Filters), a slicer selection and a column chart to cross-filter
  from (Cross), a page filter (PageF) and single-select slicers with nothing selected (Single,
  Radio). Start Desktop with `oracles/interaction-oracle/launch.ps1` (it prints the engine's port and
  opens the DevTools port), run the DAX text comparisons with `replay.ps1 -Port ENGINE -Queries
  DIR\queries.json -Out dax.json`, and read each page with `node checks.mjs PORT OUT.json PAGE
  [--click X,Y]... [--ctrl] [--viewport W,H] [--stay]`: per visual, its text nodes, thin lines,
  SVG paths (stroke width and the page zoom), buttons and grid rows, after optional clicks (X,Y in
  the page canvas's pixels) or at another view size (another page zoom). Read in docs/dev/render.md,
  "Titles, line width, action buttons and single select", and docs/formats/export-data.md, "DAX
  comparisons of text".
- Axis ticks: `node ticks.mjs PORT OUT.json PAGE...` (Desktop started as `capture.ps1` starts
  it) clicks each page tab and writes, per visual container, its box, its accessible name and
  every SVG text with the classes of its enclosing groups and its box (axis ticks are the texts
  in an axis group, the side of the plot telling the primary axis from the secondary one).
  `node highlight-ticks.mjs PORT OUT.json PAGE...` reads the same, clicks the first column of
  each page's first visual (a column chart), reads again and clicks it again to clear. Read in
  docs/dev/render.md, "Secondary value axis" (combo reports built from the cases of
  `crates/engine/tests/desktop/combo_secondary_g196.json`).

- `overflow OUT.pbix CMDS.json LAYOUT.json`: visuals whose content overflows (G165): lines over a
  number and a date axis of 5,000, 50,000 and 500,000 points with a spike and a dip, one and three
  value fields (Num, Date), three legend series and columns over a number axis (Legend), column
  charts of 10 to 200 text categories (Few), line and column charts of 100 to 5,000 (Cats), a
  matrix of 60 column groups (Wide) and a table of 300 rows (Rows); in one `bicraft-cli run`.
  Start Desktop with `oracles/interaction-oracle/launch.ps1`, then `node overflow.mjs PORT OUT.json
  PAGE [--drag I,TO] [--wheel I,DELTA,TIMES] [--keep-page] [--dump]` writes, per visual, its
  paths' point counts, first, last, lowest and highest points (all of them with `--dump`), the x
  axis' ticks, its rects, texts, scroll bars and grid cells, after dragging visual I's category
  scroll bar to TO (0 to 1) or turning the wheel over it. Read in docs/dev/render.md, "What Desktop
  drew of overflowing visuals".

They write the same JSON as the Python scripts they replace (LF line ends), so the local sets
below still match. All image and text comparison is Rust too.

## Local references and the oracle test

Desktop's captures are Microsoft-rendered images: they are never committed. Keep them under
`%BICRAFT_TESTDATA%\render-oracle\<set>\` with `report.pbix` (the generated report),
`layout.json`, `desktop\` (the capture) and `render.json` (extra `report.render` parameters, e.g.
`{"ui_language": "fr-FR"}`). Sets: `synth`, `parts`, `slicers`, `grids`, `expand` and `kpis` (the
`oracle-gen` sets of the same names; the family names of `grids` are the visual keys). `cargo test -p xtask oracle` renders each set with the current renderer and
checks it against `floors\<set>.json` (per-family means: `sim`, `ink`, `ssim`, `text` floors and a
`de` ceiling, set a little below the scores of 2026-10-14); it skips with a note when the
references or Segoe UI are missing. After a deliberate change, regenerate the floors from
`render-compare --json` (`families`).
