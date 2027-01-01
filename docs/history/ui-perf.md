# UI speed tests

The engine has its benches ([benches.md](../dev/benches.md)); these tests time the window
itself. They follow the Crafting Apps' method ([method.md](../dev/method.md)): DeckCraft drives its
egui window with egui_kittest, without a GPU or a window on screen, and asserts generous
bounds that catch a regression of an order of magnitude without failing on a busy machine.

## What DeckCraft does

Read from the public repository (`storytold/deckcraft`, `main`, 2026-11-19):

- **UI soak** (`crates/ui-egui/src/ui_soak_tests.rs`): seeded random clicks, drags, keys,
  typing and scrolling over the sample deck, with invariants every ten actions (documents
  valid, bounded undo, journal, thumbnail and texture caches, no caught panic) and a **mean
  frame under 250 ms**, "generous for slow CI machines". 150 actions in the gate, a long run
  behind `#[ignore]` and an environment variable.
- **Huge documents** (`crates/ui-egui/src/huge_deck_tests.rs`): structural rather than timed.
  Over 800 to 2,000 slides, the outline, thumbnail pane and sorter lay out and render only what
  is in view, and a settled pane renders nothing more (counted renders, not wall time).
- **`cargo xtask bench`** (`xtask/src/bench.rs`): the release CLI times open, render, save and
  export, compared with a saved baseline JSON (a step 1.5 times slower is flagged). It measures
  no frame rate (its docs/gaps.md says so).
- Its tests build with `opt-level = 1` for the workspace and 2 for dependencies, as BIcraft's.

## What BIcraft measures

`crates/ui/src/tests/speed_ui_tests.rs` opens a generated report in the window as the desktop
runs it: the engine session on a worker thread, as `apps/bicraft-desktop/src/local.rs` does
(snapshot published after each change and again while visuals wait for data), and the pages on
the render thread. The model is `Sales(Id, Product, Region, Amount, Qty)` made by M, a
calculated column and three measures; the report has 8 pages of 10 visuals (three cards, a
slicer, a table, a matrix, column, line, pie and bar charts). The window is 1600 × 960 at 60
frames a second.

A **frame** is one egui pass plus the tessellation of its shapes into meshes (what the CPU does
before the GPU; no GPU work is timed). A **latency** is the wall time from the input to its
result on screen. Scenarios:

| Scenario | Measured | Budget (gate / nightly) |
|---|---|---|
| Opening | first frame; first snapshot (since 2026-11-25 the pages without their data); first page drawn with all its data | 30 s / 120 s to the page |
| Idle, Report view | 120 frames; and the window asks for no further frame | median 250 ms, max 2 s |
| Page tabs | click to the new page drawn with its data (P2, P5, P1) | 10 s / 60 s |
| Drag a visual | 60 pointer moves of the drag; release to the moved visual drawn | frames as above; 10 s / 60 s |
| Resize a visual | 60 moves of its bottom-right handle; release to the visual drawn at its new size; the frames whose content is drawn at another size than its outline | frames as above; 10 s / 60 s; no such frame |
| Format visual | click to the pane read (`visual.props` answered); the frames after | as above |
| DAX formula bar | 19 characters typed, two frames each | frames as above |
| Data view | switch to the first rows; 60 wheel events over the whole table; the rows scrolled to read | as above |
| Transform data | click to the Power Query editor's preview | 10 s / 60 s |
| Scroll a table, a matrix, a column chart, a list slicer | past the snapshot's 1,000 rows: the thumb dragged to six tenths of its track (in one move), then a turn of the wheel of 500 rows, then End on the scroll bar, each from the input to the rows drawn; the frames while waiting | frames as above; 10 s / 60 s |
| Line over every row | click on its page to the line over a continuous axis of every row drawn | 10 s / 60 s |
| Sort by text | `visual.set_sort` of the large table by a text column to the sorted rows drawn | 10 s / 60 s |
| 20 visuals | click on the page to its 20 visuals drawn; then `report.export_pdf` of that page | 10 s / 60 s |

`day_speed_ui_tests.rs` (since 2026-12-29) times what these leave out: each built-in template opened, a report of twenty visuals opened,
its pages turned, a visual dragged and the move undone, a table of every row turned by the wheel, the searches of the fields and of the commands; it
counts the pages rendered for each.

The last four lines run on a second report over the same data (`speed_scroll.rs`: a column of one
value per row, one large visual a page, then the page of 20), so the first report, and the
measures made on it, stay as they were.

The budgets are bounds, not targets: the gate's are 10 to 40 times the medians below. The
frame bounds were first set to 50 ms and 1 s; with `cargo test` running the crate's 330 tests
on all cores, the Format pane's median frame reached 72 ms, so they are 250 ms (DeckCraft's
figure) and 2 s. Under nextest, `.config/nextest.toml` gives these tests every thread
(`threads-required = "num-cpus"`), so no other test runs beside them.

- **Gate:** `tests::speed_ui_tests::a_large_report_stays_responsive`, 100,000 rows, about 5 s.
- **Nightly:** `tests::speed_ui_tests::a_million_row_report_stays_responsive`, 1,000,000 rows,
  about 20 s, in `xtask/src/heavy.rs` ([ci.md](ci.md)).

`cargo test -p bicraft-ui --lib speed_ui_tests -- --nocapture --test-threads 1` prints the
table of every measure.

## Comparing two builds

Run it before each release, on an idle machine ([releasing.md](../dev/releasing.md)):

```text
cargo xtask ui-speed --base REV [--runs 3] [--same-suite]
cargo xtask ui-speed --clean
```

It builds the suite in release for `REV` and for the working tree, each in its own folder under
`<target>/ui-speed` (reused by the next run), runs every speed test of both, the builds taking
turns, and prints for each measure the median and range on both sides and the ratio of the
medians. A measure is marked `SLOWER` or `faster` only when the two ranges do not overlap and the
medians are more than 10 % apart; with one run nothing is marked. A measure `REV` lacks is `new`,
one only it has is `gone`. With `--same-suite`, `REV`'s window is driven by the working tree's tests, so gestures it had
no test for are compared too; it holds as long as those tests build there. The table and every run's output are kept in
`<target>/ui-speed/runs`. A comparison is meaningful for the measures the two suites make the same
way. With some 200 measures, a few marks can come from chance alone: confirm one with `--runs 5`.

## Measured

**Measured** on 2026-11-19: Windows 11, AMD Ryzen AI 9 365 (20 threads), 31 GB, rustc 1.99.0,
egui_kittest 0.36.2, the test profile (workspace `opt-level = 1`, dependencies 2), the tests
alone (`--test-threads 1`) on a machine shared with other agents' builds. Ranges over three
runs (gate) and two runs (nightly); they vary by up to 3 times with the load.

| Measure | 100,000 rows | 1,000,000 rows |
|---|---|---|
| First frame | 0.7–0.8 ms | 0.6–0.8 ms |
| First page drawn with its data | 0.82–1.11 s | 7.9–11.8 s |
| Idle frame, median (max) | 1.5–6.1 ms (10.6–18.2 ms) | 2.0–5.7 ms (5.2–20.0 ms) |
| Page tab, click to drawn (median of 3) | 135–214 ms | 118–304 ms |
| Drag frame, median (max) | 2.0–9.5 ms (3.6–23.8 ms) | 1.8–4.7 ms (6.0–9.3 ms) |
| Drag release to drawn | 113–221 ms | 121–176 ms |
| Format visual, click to read | 10–28 ms | 138–212 ms |
| Formula bar frame while typing, median (max) | 2.2–7.3 ms (3.1–16.4 ms) | 2.3–4.3 ms (3.6–13.3 ms) |
| Data view, switch to first rows | 8–18 ms | 11–17 ms |
| Data view scroll frame, median (max) | 1.1–3.2 ms (2.0–7.0 ms) | 1.1–2.6 ms (2.4–10.5 ms) |
| Data view, scrolled rows read | 18–42 ms | 39–59 ms |
| Transform data, click to preview | 0.55–0.99 s | 5.7–9.1 s |
| Power Query editor frame, median (max) | 3.4–8.6 ms (14.8–32.7 ms) | 3.9–6.5 ms (16.6–31.4 ms) |

Reading the table:

- Every frame stays under 33 ms (30 frames a second) at both sizes; frames do not grow with the
  row count, since the grids lay out only the rows in view.
- What grows with the rows is engine work off the window's thread: opening (the M query that
  generates the table, evaluated in full) and the Power Query preview, which evaluates the
  query at its step (5.7–9.1 s at a million rows; since 2026-12-01 only the rows it shows, see
  "Power Query preview and the row-by-row fallback" below). The window keeps drawing meanwhile.
- The idle window settles: after a few frames it requests no repaint.

## Starting the app

From the double click to the first page with its data, on several threads at once
(`apps/bicraft-desktop/src/main.rs`, since 2026-12-23):

- **The graphics cards** are listed from the start of `main` (`graphics.rs`): on Windows this starts the
  driver of each one, the longest step of all. eframe then finds them open, and takes the card wgpu would
  have chosen from its own list instead of having them listed a second time.
- **The file** is opened before the window is asked for (`App::start`): a small report is computed before
  the window is there.
- **The page shown comes first** (`publish` in `local.rs`; `SnapshotLimits::shown_page_only` and
  `validate`): the pages without data, then the shown page's visuals, sent every 100 ms with those that are
  ready, then the other pages and the checks of the model and the report. Nothing waits between two of
  these steps, and what the person asks for goes before what is left. Until the checks are done the Info
  page says "Checking…" and the control channel does not say the app is idle.
- **A table with no kept data** is loaded by its query: the status bar says which one is loading.
- **The formatting options of the visual types**, read from more than 1 MB of schema, are read on a thread of
  their own.
- **The start screen** reads the pictures of the templates in view only.

### Timing the start

`BICRAFT_TIMINGS=FILE` makes the app append one line per step to FILE: microseconds since 1970, the
thread and the step (`crates/env/src/timings.rs`). It names steps, counts and visual types, never a file,
a field or a value; without the variable nothing is written.

```text
process started                             main begins
graphics cards opened                       the driver of each card is loaded
window asked for                            the file is already being read
file.open done                              the model and the report are read
snapshot N ready                            1: the pages; then the shown page's data; then the rest
window and graphics device ready
frame N starts, frame N laid out            the first 12 frames, or BICRAFT_TIMINGS_FRAMES=N of them
page render starts, page rendered           the page's picture
page shown, 4 of 4 visuals with their data
```

The window appears once a frame is painted, which no step says: "frame 3 starts" comes just after.

### Measured on 2026-12-23: starting and opening

One Windows laptop shared with other builds, a build close to the release one (no link-time optimization, 16
units), before and after taken in turns, `BICRAFT_TIMINGS` in both. Best / median in milliseconds of 5 starts (2
where marked), from the creation of the process; the processor time is what all the threads had used by
then. The files are BIcraft's own: the Retail template, and the reports of
[Opening a file from disk](#opening-a-file-from-disk) with 1 and 10 million rows.

| From the double click to | Before | After | Processor before | Processor after |
|---|---:|---:|---:|---:|
| the start screen | 559 / 577 | 494 / 504 | 406 / 422 | 438 / 469 |
| Retail, PBIP: first page with its data | 702 / 732 | 500 / 565 | 797 / 797 | 703 / 813 |
| Retail, PBIX | 712 / 713 | 454 / 486 | 766 / 813 | 625 / 641 |
| 1 M rows, PBIX | 1,250 / 1,321 | 498 / 597 | 2,375 / 2,500 | 1,766 / 1,813 |
| 10 M rows, PBIX | 2,245 / 2,518 | 606 / 632 | 3,641 / 4,078 | 1,672 / 1,859 |
| 10 M rows, PBIX: its frame without data (2) | 615 | 479 | 844 | 1,188 |
| 1 M rows, PBIP without kept data: its frame (2) | 552 | 480 | 547 | 953 |
| the same with its data, loaded by M (2) | 9,583 | 8,421 | 10,859 | 9,125 |

In a window already open, from the opening of the file to its first page with its data (3 openings, 2 for the
last row):

| File | Before | After |
|---|---:|---:|
| Retail, PBIP, the first file of the session | 254 / 381 | 157 / 192 |
| Retail, PBIX, the next one | 177 / 211 | 150 / 180 |
| 1 M rows, PBIX | 805 / 870 | 126 / 130 |
| 10 M rows, PBIX | 1,724 | 572 |

What each change gave, in the same conditions:

- The graphics cards listed ahead and once: the start screen from 544 / 549 to 495 / 526, and from 560 / 655
  to 462 / 482 in another session.
- The file opened while the window is made: the opening starts 30 ms after the double click instead of after the
  window, about 400 ms later. A small report is computed before the window is there, which is then the only wait.
- The page shown first, the checks and the other pages after: the 1 M row file above, whose third page
  takes 0.7 s.
- The formatting options read on their own thread: 60 ms less before the first file's pages.

Left ([G270](../gaps-open.md#g270-a-projects-tables-are-loaded-again-in-every-session-2026-12-23),
[G271](gaps-done.md#g271-the-window-is-there-later-than-200-ms-2026-12-23-closed-2027-01-01)): a small report's page does not have its data within 100 ms of its opening. The start screen comes
about half a second after the double click, most of it the graphics drivers: kept so, decided by the maintainers on 2026-12-31 (an aim of 200 ms is
taken back).

### A project's tables, from the second session on (2026-12-23)

The rows a session loads from its queries are kept for the next one
([storage-engine.md](storage-engine.md#tables-kept-between-sessions-cratesenginesrcpreview_keptrs-2026-12-23-g270)).
**Measured** on Linux, 4 virtual cores, 16 GB, a release build without link-time optimization: `bicraft-cli render` of a project's page,
a column chart and a table over `Sales` (1,000,000 rows, 5 columns, no kept data), from the start of the program to its
end. Three runs each (the first session once), the picture the same byte for byte. The window was not timed.

| `Sales` comes from | Nothing kept | The first session, which keeps the rows | The next ones | Kept file |
|---|---:|---:|---:|---:|
| numbers and texts made by M | 7.90 / 9.46 / 11.05 s | 9.13 s | 0.29 / 0.35 / 0.37 s | 19 MB |
| a CSV file of 35 MB | 1.55 / 1.60 / 1.78 s | 2.10 s | 0.35 / 0.35 / 0.40 s | 19 MB |
| the same with a column added, a filter and the column removed | 2.57 / 2.63 / 2.81 s | 2.68 s | 0.33 / 0.36 / 0.50 s | 16 MB |

## Opening a file from disk

`apps/bicraft-desktop/src/tests/open_speed_tests.rs` opens a `.pbix` and a `.pbip` that BIcraft
wrote itself (`Sales` of N rows made by M, a calculated column, three measures; page 1 with two
cards, a slicer, a table, a matrix, a column chart, a line chart and a gauge, page 2 with a pie
and a bar chart; the project's `.pbi/cache.abf` from the package's data) through the window's
real path: `App::open_path`, the local source of `src/local.rs` on its worker thread, the render
thread. It also takes the file apart on the test's thread, stage by stage: reading it, unzipping
it, decompressing the `DataModel` (XPress9), reading its backup's metadata (ABF, SQLite),
`file.open` in full, the snapshots until every visual has its data (with each visual's
evaluation time from the Performance analyzer), and rendering page 1. The gate opens 100,000
rows, under 60 s. `BICRAFT_OPEN_BENCH_ROWS=1000000,10000000` times larger files, generated once
into `BICRAFT_OPEN_BENCH_DIR` when it is set; the files under `BICRAFT_TESTDATA` are timed too
when it is set, printed by number only.

```text
cargo test -p bicraft --lib open_speed -- --nocapture --test-threads 1
```

## Measured on 2026-11-25: opening and resizing

**Measured** on the maintainers' laptop (the machine above), Windows 11, rustc 1.99.0, in a
**release-like** profile: `cargo test --release` with `CARGO_PROFILE_RELEASE_LTO=false` and
`CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16` (opt-level 3 without the release build's thin LTO), the
tests alone, two runs each (one run for "before"); other builds may have been running. The
local test-data folder was not set, so no real file was timed. BIcraft's own numbers only.

Opening a file from disk, until page 1 is drawn:

| File | Before: page 1 drawn (with its data) | After: page 1 drawn (no data yet) | After: page 1 drawn with its data |
|---|---|---|---|
| 100,000 rows, `.pbix` (1.1 MB) | 123 ms | 33–34 ms | 92–95 ms |
| 100,000 rows, `.pbip` | 122 ms | 31–35 ms | 97–103 ms |
| 1,000,000 rows, `.pbix` (12 MB) | 591 ms | 54–72 ms | 324–339 ms |
| 1,000,000 rows, `.pbip` | 566 ms | 37–40 ms | 309–313 ms |
| 10,000,000 rows, `.pbix` (128 MB) | 133 ms | 126–127 ms | no data (below) |
| 10,000,000 rows, `.pbip` | 155 ms | 26–28 ms | no data (below) |

Stages of the 1,000,000-row `.pbix`, before → after: reading the file 4.7 ms, unzipping it
3.4 ms, decompressing its `DataModel` (12 → 29 MB) 18 ms, the metadata 1.4 ms, `file.open` in
full 22 ms; the first snapshot, which runs every visual's query, **486 → 213 ms** (each visual
32–81 ms → 10–44 ms); a snapshot afterwards, every result cached, 5 ms; rendering page 1 at
scale 1, 62–74 ms. At 10,000,000 rows, decompressing the 128 MB `DataModel` (384 MB of backup)
takes 124–145 ms and `file.open` 110–117 ms.

Resizing a visual (the column chart of the 100,000- and 1,000,000-row reports above):

| Measure | Before | After |
|---|---|---|
| Frames of the drag, median (max) | 1.7–3.5 ms (4.6–6.2 ms) | 1.9–2.6 ms (5.2–7.0 ms) |
| Frames drawing the content at another size than the outline | 58 of 60, then 13–15 after the release | 0 of 60, 0 after the release |
| Release to the visual drawn at its new size | 61–65 ms | 61–75 ms |

What changed:

- **Resize.** While the handle moves, each resized visual's content is drawn from the page image
  on screen, scaled into its outline, over its old place filled with the colour behind it; after
  the release it stays so until the page rendered at the new size is on screen
  (`crates/ui/src/canvas.rs`, `previews`). Before, the image kept the old size until the engine
  and the renderer answered (one frame lagging the outline per pointer move, about 60 ms after
  the release). The engine still renders the page once, at the end.
- **Opening.** The local source publishes the opened file's pages without their data first (a
  snapshot that runs no query), then the snapshot that runs them (`apps/bicraft-desktop/src/local.rs`,
  `publish_opened`): the report is drawn while the queries run, instead of a blank page. Since
  2026-12-23 the shown page's queries run before the others' ([Starting the app](#starting-the-app)).
- **A cold visual's query.** Its grouping numbered each of a table's rows through a hash map
  (one entry per row, about 30 ms a visual at 1,000,000 rows); a table of slots does it when the
  grouping columns have at most 2^20 key combinations (`crates/engine/src/preview.rs`,
  `table_groups`). The results are the same.

What remains slow, and why:

- **Tables over 2,000,000 rows showed no data in the window**, and **the first snapshot's
  queries** went through the viewer's own row-by-row evaluator: both addressed the same day, see
  "Visuals through the storage engine" below.
- **Rendering a page** takes 60–75 ms at scale 1 for 8 visuals; it runs after every edit, on the
  render thread.
- **The generated report of the UI test** opens in 0.7 s at 100,000 rows and 6.3 s at 1,000,000
  in the release-like profile: its table is an M query evaluated in full at open (no stored
  data), not a file's stored rows.

## Measured on 2026-11-25: visuals through the storage engine (G70)

**Measured** on the same laptop, Windows 11, in the same **release-like** profile as above
(`cargo test --release`, `CARGO_PROFILE_RELEASE_LTO=false`, `CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`),
`open_speed_tests` with `BICRAFT_OPEN_BENCH_ROWS=100000,1000000,10000000` on the same generated
files, two runs before and two after; other builds were running on the machine. BIcraft's own
numbers only.

| File | First snapshot, before | First snapshot, after | Page 1 drawn with its data, before | After |
|---|---|---|---|---|
| 100,000 rows, `.pbix` | 70–82 ms | 21–61 ms | 85–97 ms | 65–90 ms |
| 100,000 rows, `.pbip` | 32–33 ms | 19–20 ms | 91–123 ms | 65–100 ms |
| 1,000,000 rows, `.pbix` | 204–235 ms | 36–42 ms | 304 ms | 105–134 ms |
| 1,000,000 rows, `.pbip` | 229–231 ms | 53–64 ms | 282–312 ms | 103–138 ms |
| 10,000,000 rows, `.pbix` | 5 ms, **0 of 8 visuals** (an error each) | 54–60 ms, 8 of 8 | no data | 221–263 ms |
| 10,000,000 rows, `.pbip` | 139–168 ms, **0 of 8 visuals** | 188–216 ms, 8 of 8 | no data | 265–270 ms |

Each visual of page 1 at 1,000,000 rows took 7–48 ms before, 0.1–29 ms after. The `.pbip`'s
first visual includes reading its `.pbi/cache.abf` (about 130–160 ms at 10,000,000 rows, before
and after).

What changed (`crates/engine/src/preview.rs`, `grid`): a visual with a value field is evaluated by
the general evaluator first, whose aggregations the storage engine answers with one grouped scan
over the columns' codes for every cell (as `dax.evaluate`), cached between the visuals of a
snapshot; the row-by-row evaluator runs only when the general evaluator cannot (more than
20,000 groups, the work it allows), and only it keeps the 2,000,000-row cap
(`SnapshotLimits::data_table_rows`). A visual of columns only keeps the row-by-row evaluator
first. Results are the same, real-number sums to their last digits (`preview_grid_tests.rs`);
the memory is that of the storage engine, under the session's memory limit
([beyond-ram.md](beyond-ram.md)); the window's memory was not measured.

## Measured on 2026-12-01: Power Query preview and the row-by-row fallback (G70)

**Measured** on the same Windows 11 laptop (20 threads, 31 GB), `bicraft-cli run` of a release
build with `CARGO_PROFILE_RELEASE_LTO=false` and `CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`
(release-like, as above), before and after the change, each command run two or three times;
other work may have been running on the machine. Synthetic files generated for the run and
deleted after. BIcraft's own numbers only.

| Command | Before | After |
|---|---|---|
| `query.preview` (1,000 rows) of a 1,000,000-row CSV: `Csv.Document`, promoted headers, types, an added column, a filter | 8.1–10.1 s | 84–306 ms |
| `query.profile` (first 1,000 rows) of the same query | 8.5–15.3 s | 97–196 ms |
| `query.preview` of the UI test's generated table (`List.Numbers`, `List.Transform`, `Table.FromColumns`, 1,000,000 rows) | 11.1–11.3 s | 8–26 ms |
| A table visual of 100,000 groups and a measure over 3,000,000 rows (`perf.refresh`, warm) | `unsupported` (the 2,000,000-row cap) | 364–426 ms, drawn |
| The same over 10,000,000 rows | `unsupported` | 353–388 ms, drawn |

`elapsed_ms` of the command (the preview's) or `evaluation_ms` of the Performance analyzer (the
visual's second refresh; the first, 4–15 s before and after, also builds the storage engine's
columns from the loaded table). The previews return the same rows, columns and types before and
after. The process's peak working set was the same before and after (about 1.0 GB at 3,000,000
rows, 3.8 GB at 10,000,000, mostly the loaded table).

What changed:

- **The preview evaluates what it shows** (`crates/data/src/m/eval/prefix.rs`,
  [formats/data-sources.md](../formats/data-sources.md) "First rows only"): `Table.FirstN` with a
  literal count, as `query.preview` and `query.profile` wrap the query, runs the steps that allow
  it on their input's first rows, a filter on a few more, and stops `Csv.Document` after them.
  Before, the query was evaluated whole and cut. A sort, a grouping or a join still evaluates its
  input whole; `Csv.Document` still reads and decodes the whole file (most of the 84–306 ms
  left).
- **The row-by-row fallback streams its rows** (`crates/engine/src/preview.rs`,
  `Eval::table_groups`): the grouping key of each row is computed a block of 65,536 rows at a
  time (before: a 16-byte key and a copy of each grouping column's codes per row), and compressed
  columns are read a block at a time instead of unpacked. It now reads any table the storage
  engine reads (`SnapshotLimits::data_table_rows` defaults to that limit) and caps what grows
  with the result instead: at most 2,000,000 groups a visual, the reason naming that cap. View as
  keeps its own 2,000,000-row cap.

## Measured on 2026-12-02: the release build, memory, the diagram and a soak (G70)

**Measured** on the same Windows 11 laptop (AMD Ryzen AI 9 365, 20 threads, 31 GB, about 16 GB
free), rustc 1.99.0, egui_kittest 0.37.0, in the **release profile itself** (`cargo test
--release`: opt-level 3, thin LTO, one codegen unit), each test alone (`--test-threads 1`); two
or three other agents' `rustc` processes were running, the processor at 4–22 % before the runs
(66 % before the 1,500-action soak and the open runs). Two runs each unless said. BIcraft's own
numbers only; frames are egui's pass and tessellation (no GPU).

New in `speed_ui_tests.rs`:

- **Memory**: the process's working set and its peak after opening and at the end (Linux:
  `VmRSS`, `VmHWM`; Windows: `Get-Process` of the test process).
- **A saved baseline**: `BICRAFT_UI_BENCH_OUT=FILE` writes a run's measures as JSON;
  `BICRAFT_UI_BASELINE=FILE` compares the next run with it and prints each measure, "slower"
  when over 1.5 times its baseline and 2 ms more (slowest frames printed, never flagged). It never
  fails a run: the load of a shared machine moves the numbers more than that (a run at 66 %
  load flagged a slowest page tab at 2.1 times and the Power Query preview at 1.6 times).
- **The Model view's diagram** (`a_model_of_hundreds_of_tables_stays_responsive`): a model of
  300 tables of six columns related in a tree, the diagram drawn whole, idle (and asking for no
  further frame), panned, zoomed, a card dragged.
- **A soak** (`random_input_keeps_the_window_responsive`): seeded random clicks, drags, keys,
  typing, wheel, page tabs, undo and view switches over the 8-page report (20,000 rows); every
  ten actions no command or page drawing ended in an internal error and the mean frame is under
  250 ms; at the end every call is answered. 150 actions in the gate, 1,500 nightly
  (`BICRAFT_UI_SOAK_ACTIONS`, `BICRAFT_UI_SOAK_SEED`; [ci.md](ci.md)). Its first long run found
  a fault of the test itself (a page renamed or deleted by the random input), not of the app.

| Measure (release) | 100,000 rows | 1,000,000 rows |
|---|---|---|
| First snapshot | 60–62 ms | 60–63 ms |
| First page drawn with its data | 0.69–0.71 s | 6.9–7.1 s |
| Idle frame, median (max) | 2.0–2.7 ms (25–45 ms) | 3.9–4.0 ms (7–29 ms) |
| Page tab, click to drawn (median of 3) | 72–82 ms | 105–115 ms |
| Drag frame, median; release to drawn | 2.1–2.3 ms; 78 ms | 4.5–5.1 ms; 103–107 ms |
| Resize frame, median; release to drawn | 1.7–2.3 ms; 51–72 ms | 3.7 ms; 76–79 ms |
| Field dragged onto a visual: release to bound; to drawn | 31–34 ms; 51–59 ms | 47–49 ms; 80–83 ms |
| Format visual, click to read | 9.5–10 ms | 15 ms |
| Formula bar frame while typing, median | 1.5–1.7 ms | 3.0–3.2 ms |
| Data view: switch to first rows; scroll frame, median; scrolled rows read | 33 ms; 1.1 ms; 14–17 ms | 284–289 ms; 1.1–1.2 ms; 36–45 ms |
| Transform data, click to preview; editor frame, median | 29–30 ms; 3.6–5.1 ms | 45–51 ms; 5.9–6.7 ms |
| Working set after opening (peak) | 62–76 MiB (82–96 MiB) | 102 MiB (597–605 MiB) |
| Working set at the end (peak) | 111–119 MiB (111–139 MiB) | 177 MiB (597–605 MiB) |

The million-row peak is the generated table's M evaluation at open (the report has no stored
data); the window itself holds about 100–180 MiB.

| Model view, 300 tables (release) | |
|---|---|
| Switch to the diagram, drawn | 59–68 ms |
| Idle frame, median (p95) | 13.1–13.5 ms (17–19 ms) |
| Panning frame, median | 12.1–12.2 ms |
| Zooming frame, median | 8.6–9.5 ms |
| Dragging a card (laid out again each move), median | 13.3–13.6 ms |
| Working set at the end (peak) | 186 MiB (188 MiB) |

| Soak (release) | 150 actions (two runs) | 1,500 actions (one run, 66 % load) |
|---|---|---|
| Frames | 609 | 6,012 |
| Frame median, p95, max | 3.1–3.8 ms, 8.9 ms, 53–62 ms | 8.4 ms, 34 ms, 118 ms |
| Working set after opening → at the end (peak) | 58–59 → 91 MiB (93–94 MiB) | 73 → 112 MiB (115 MiB) |

Opening from disk (`open_speed_tests`, release, `BICRAFT_OPEN_BENCH_ROWS=1000000,10000000`):

| File | First snapshot | Page 1 drawn (no data yet) | Page 1 drawn with its data | Rendering page 1 |
|---|---|---|---|---|
| 1,000,000 rows, `.pbix` | 48–74 ms | 46–57 ms | 99–137 ms | 61–83 ms |
| 1,000,000 rows, `.pbip` | 50–67 ms | 36–42 ms | 162–220 ms | 58–81 ms |
| 10,000,000 rows, `.pbix` | 112–151 ms | 171–178 ms | 294–364 ms | 68–115 ms |
| 10,000,000 rows, `.pbip` | 293–296 ms | 35 ms | 392–457 ms | 61–77 ms |

Reading the tables:

- **No regression** against the release-like numbers of 2026-11-19 and 2026-11-25: every frame
  of the report stays under 10 ms at the median at both sizes; latencies are lower in the release
  build (Transform data 0.55–0.99 s in the test profile on 2026-11-19, 29–51 ms now with the
  first-rows preview of 2026-12-01).
- **The diagram is the heaviest view**: an idle frame of 13 ms with 300 tables in view, against
  2–4 ms for the report. Timed by hand in the test profile, about a quarter is the Model pane on
  the right, which lays out every row of its tree each frame, a third the canvas (cards and
  relationship lines in view only), the rest the tessellation of the cards' shapes and text.
  It stays under a 60 Hz frame at the median and asks for no frame when idle, so it was not
  changed; laying out only the Model pane's rows in view would take its quarter off.
- **Memory** grows with what was opened and shown (pages, the Data view's rows, the Power Query
  preview), then stays: the soak's working set is the same order after 150 and 1,500 actions
  (91 and 112 MiB).

The row-by-row fallback's cap (`crates/engine/src/preview.rs`, `count_group`): without a memory
limit it still makes at most 2,000,000 groups a visual (what grows per group is kept, not
streamed); **under a memory limit** (`BICRAFT_MEMORY_LIMIT`, [beyond-ram.md](beyond-ram.md))
each group is counted against it instead (512 bytes a group, an estimate of its key, index,
values and output row, reserved 16,384 groups at a time in the session's pool as query memory and
given back after the evaluation), so a visual makes as many groups as the limit admits, up to the
group numbers' range; over it the reason names the limit
(`under_a_memory_limit_the_fallback_makes_the_groups_it_admits`, seen failing with the old cap).
A top N kept while grouping would not lift the cap: every group's aggregate needs every row.

## Measured on 2026-12-22: large visuals

**Measured** with `cargo xtask ui-speed --base f647fa12 --runs 3` on the laptop above (release
profile), medians of three runs; other sessions were using the machine (processor 2–63 % at the
samples taken during the runs). BIcraft's own numbers only.

| Measure | 100,000 rows | 1,000,000 rows |
|---|---|---|
| Table: thumb drag; wheel; End, to drawn | 1.3 s; 0.36 s; 0.15 s | 4.7 s; 0.45 s; 3.5 s |
| Matrix | 0.42 s; 0.34 s; 0.32 s | 11.0 s; 0.61 s; 12.6 s |
| Column chart | 0.36 s; 0.37 s; 0.39 s | 3.0 s; 0.87 s; 2.9 s |
| List slicer | 0.40 s; 0.21 s; 0.08 s | 3.3 s; 0.78 s; 0.22 s |
| Sort the table by text | 1.1 s | 3.6 s |
| Line over every row | 0.59 s | 0.87 s |
| Page of 20 visuals; its PDF export | 0.29 s; 0.47 s | 0.44 s; 0.31 s |

The window keeps drawing while it waits (median frame about 2 ms; the slowest frames of the
table and matrix scrolls at 1,000,000 rows reached 0.3–0.45 s). The waits are spent off the
window's thread, reading the rows (`visual.rows`) and rendering the page; they were not profiled
apart. Against `f647fa12`, for the measures both have, nothing was marked slower.

### Large visuals after G246 (2026-12-22)

**Measured** with `cargo xtask ui-speed --base 9769939e` (three runs of each build in turns, release
profile) on the same laptop, little else running (processor at 14 and 17 % in the samples just
before and just after the runs). Medians, before and after, 1,000,000 rows:

| Measure, to drawn | Before | After |
|---|---|---|
| Table: thumb drag; wheel; End | 1.72 s; 0.14 s; 1.05 s | 1.69 s; 0.22 s; 0.09 s |
| Matrix | 4.85 s; 0.15 s; 5.01 s | 0.08 s; 0.16 s; 0.08 s |
| Column chart | 1.83 s; 0.21 s; 1.78 s | 0.16 s; 0.18 s; 0.18 s |
| List slicer | 1.75 s; 0.10 s; 0.05 s | 1.67 s; 0.10 s; 0.05 s |

The drag of the table and of the slicer is their first window: their whole result is evaluated then
([G247](gaps-done.md#g247-the-first-window-of-a-large-visuals-rows-2026-12-22-closed-2026-12-23), closed since). At 100,000 rows
the chart's drag and End went from 0.19 s to 0.05 s and the matrix's from 0.15 and 0.13 s to 0.09
and 0.08 s. One measure is marked slower: the matrix's wheel at 100,000 rows, 142 ms (135–152)
to 170 ms (161–336); its cause was not looked for. The table's wheel at 1,000,000 rows has a higher
median too, but its ranges overlap (133–215 and 141–218 ms).

### The first window of a large result after G247 (2026-12-23)

**Measured** on `visual.rows` itself, through `bicraft-cli mcp`, not to the rows drawn: the UI speed
test was not run. The table (`Id`, `Product`, `[Total]`) and the list slicer (`Item`) of the scenarios
above over 1,000,000 rows, the window at row 500,000 after the one at row 0, the model edited
before each so that nothing is kept; two rounds of three for each release build, in turns, beside
other sessions' builds. Same rows in both builds.

| First window | Before | After |
|---|---:|---:|
| Table | 2.4–2.9 s | 0.44–0.80 s |
| List slicer | 2.5–3.5 s | 0.05–0.09 s |

The window at the last row after it: 1–2 ms in both. A slicer whose texts were never put in order,
which the page does when it opens, takes 0.6–1.2 s.

## Measured on 2026-12-22: the interface's languages

English and French are in the code: their phrases cost nothing to find. A language from a catalogue
file ([translating.md](../dev/translating.md)) is a table read once, at its first use: 4,250 texts in 2.4 ms;
finding a phrase in it then takes about 80 ns, so a frame that shows 500 phrases spends 0.04 ms on
them (a program of its own around the same table, one Windows machine shared with other builds).

## Measured on 2026-12-23: frames since 0.12.0

**Measured** with the 1,000,000-row test, release profile, five runs of each build in turns: 0.12.0
(`482c8f83`), main (`bd57d41f`) and main with the change below. The Windows laptop above, other
sessions building at times (processor 0–96 % in the samples taken before the runs). BIcraft's own
numbers only; medians in ms, ranges in brackets.

| Measure, Windows | 0.12.0 | main | changed |
|---|---|---|---|
| Page of 20 visuals: frames, median | 13.2 (10.1–14.6) | 12.3 (10.9–14.1) | 5.9 (5.0–6.1) |
| Page of 20 visuals: frames, max | 22.8 (19.8–26.1) | 19.2 (14.0–25.9) | 9.8 (6.9–12.3) |
| Line over every row: frames, median | 3.1 (2.8–4.5) | 3.5 (2.7–4.7) | 2.2 (1.8–2.4) |
| Line over every row: frames, max | 13.0 (10.1–13.9) | 9.9 (8.7–13.4) | 5.3 (4.8–7.0) |
| Power Query editor: frames, median | 6.5 (6.2–6.8) | 7.4 (5.6–8.3) | 6.0 (4.7–8.0) |
| Page tab: median click to drawn | 84 (79–89) | 79 (77–90) | 80 (77–89) |
| Matrix: thumb drag to drawn | 77 (72–102) | 76 (74–84) | 70 (67–84) |
| Export to PDF: frames, median | 3.6 (3.4–4.5) | 3.4 (2.7–4.4) | 3.5 (3.2–4.0) |

Each frame passed over every mark of the page (up to 50,000) for the matrix's +/- buttons and a
decomposition tree's, copying the mark's action and looking its visual up in the snapshot; it does so
for the buttons only now. The Power Query editor's state, previews included, and the selected
visual, rows included, are no longer copied each frame. For the last four lines the ranges overlap:
no difference shown between the three builds.

**On Linux** (Ubuntu under WSL on the same laptop, 0.12.0 and main, five runs each; the change was not
measured there), one frame while the column chart waits for rows can take 30–68 ms: in 2 runs of 5 with
0.12.0, 4 of 5 with main. The window's thread waits for a lock of the C library's allocator then
([G267](gaps-done.md#g267-a-frame-can-wait-for-the-allocator-on-linux-2026-12-23-closed-2026-12-23)).

## Long runs of the running app (2026-12-23, Linux)

**Measured** on a Linux container (4 cores of an Intel Xeon at 2.1 GHz, 15 GB, glibc 2.39), the desktop
app itself under Xvfb with OpenGL in software, driven through its [control channel](desktop.md#control-channel-agents-drive-the-running-app);
a release build without link-time optimization, 16 units. BIcraft's own numbers only. A frame is what the app does in it, from
`frame N starts` to `frame N laid out` ([Timing the start](#timing-the-start), `BICRAFT_TIMINGS_FRAMES`):
neither the tessellation nor the drawing. "Before" is the same tree without the changes below. The two
builds took turns, nothing else running. Milliseconds: the median of the runs, their range in brackets.

| Frames | | Before | After |
|---|---|---:|---:|
| Everything below, 200,000 rows (3 runs of 40 s) | median | 3.1 (2.7–3.4) | 2.0 (1.8–2.1) |
| | 99th percentile | 10.9 (10.4–13.3) | 6.1 (5.1–6.4) |
| | slowest | 17.3 (14.0–23.2) | 15.4 (15.0–17.8) |
| Pages with a large column chart and a line, 200,000 rows (5 runs of 20 s) | median | 2.5 (2.3–2.8) | 1.7 (1.5–1.8) |
| | 99th percentile | 8.2 (7.8–8.8) | 3.6 (3.1–3.9) |
| | slowest | 12.5 (11.6–13.3) | 9.7 (8.6–13.4) |
| The same, 1,000,000 rows (3 runs of 30 s) | median | 2.2 (2.1–2.2) | 1.9 (1.8–2.1) |
| | slowest | **509 (476–513)** | **11.2 (9.1–13.6)** |
| Model view, 300 tables, a table selected and the theme changed each time (3 runs of 15 s) | median | 6.5 (6.3–7.2) | 4.3 (4.3–4.3) |
| | 95th percentile | 17.5 (17.3–22.2) | 12.9 (12.7–12.9) |

"Everything": pages of ten visuals and of one large table, matrix, chart, list slicer and line; a visual moved
and undone, slicer items picked and cleared, a measure added and undone, every view, both themes, a
refresh every other round, a second file opened and closed.

**What the window waited for** (G267). Its calls of `malloc`, `realloc` and `free` were timed one by one,
with their call stacks and the heap each piece belonged to (a library of our own put before the C
library's, not kept). Every slow `realloc` was of a piece from another thread's heap. The window freed
3.2 million pieces that the source's and the render thread had made, in 25 s: replaced snapshots, page
pictures, answers. The C library keeps some of those for the window's next small values; a list begun in
one then grows in the other thread's heap, and waits for its lock, or tidies that heap itself, after a
large result was freed there: up to 355 ms in one call at 1,000,000 rows.

**What changed.** The window frees none of them any more (`crates/ui/src/discard.rs`): it holds snapshots,
pictures and rows until nothing else uses them, then hands them to a thread that only frees; it takes
apart copies of the answers and hands the originals over too. Some 270 such pieces were freed in 15 s after it, and no
call waited on another thread's heap. The page shown was copied twice in every frame, its visuals' data included, by the
canvas and the Filters pane: half of the window's 12,000 allocations a frame. The Model pane's tree lays
out its rows in view. What is left in the slowest frames is mostly the window's thread losing its
processor to the evaluation's threads: four cores were all busy.

**What grows.** Nothing, in 20 minutes: 122 rounds of the changed build and 112 of the other, each on its own
display. After the first rounds the memory of its own (`RssAnon`) went from 404 MiB (round 18) to 411 (round
51), 411 (round 97) and 414 at the end; before the changes 406, 413, 414 and 426. File handles stayed at 17, threads
between 22 and 24. Longer runs were not made.

To do it again: start `bicraft FILE --control 0 --control-file F` with `BICRAFT_TIMINGS` and
`BICRAFT_TIMINGS_FRAMES=4000000000`, send `ui.set {"page"}`, `command`, `app.open`, `ui.close {"what":
"document"}` and `ui.wait` in a loop, and read `/proc/PID/status` after each round. One window a display: a
covered one draws nothing ([G426](gaps-done.md#g426-a-covered-window-never-tells-an-agent-it-is-idle-2026-12-23-closed-2027-01-01)).

## A window left open for days (2026-12-24, Linux)

`apps/bicraft-desktop/tests/long_day.rs` plays days of use from a seed: the desktop app with its sources, its render
thread, its settings and its recovery folder, drawn without a graphics card. Files are opened and closed, pages turned, measures
added, undone and saved, a table read again from a web server that goes and comes back, the theme, the language and the
window's size changed, the clock moved on eight hours, a save refused by the disk, the file written by another program.
After each act the document's measures are those the test gave it; after each round every file is closed, no message is
left, and threads, open files and textures are those of the first rounds. With files open and without, the
window asks for no frame but the caret's.

```text
BICRAFT_DAY_ROUNDS=60 cargo test -p bicraft-desktop --test long_day -- --nocapture   # 6 rounds in the gate
```

**Measured**, BIcraft's own numbers, on a Linux container of 4 cores, test profile: 240 rounds (6,000 acts, 10 minutes), every
file closed at the end of each. Threads 5 and open files 5 from the first round to the last; the font's texture and
the pictures of the report templates, kept once in each language shown; the
process's resident memory 130 MiB after the first round, 156 after 50, 168 after 110 and 170 at the end; the median
frame of one same page 2.8 ms, within its noise. The rise of the first hundred rounds is the C library's (125 MiB at first and 135 to
138 from round 50 on with `MALLOC_ARENA_MAX=1`).

The app itself, under Xvfb with OpenGL in software, was driven through its control channel as well (test profile): 12,000
acts in 45 minutes, 630 of them a save on a disk that was full and 638 a refresh whose server was gone. With every file closed, its
memory of its own (`RssAnon`) was 128 MiB after the first round, 136 after 15, between 145 and 171 from then on and 146 at the end; its
handles stayed at 16 and its threads at 22, no edit was lost and no message stayed.

**At rest** the window draws nothing. What woke the processor was the look at each open file and its folders, every 150 ms:
six files open, the process woke 109 times a second, and 75 since they are looked at once a second after a quiet minute
([desktop.md](desktop.md#live-reload)); 69 of those are the control channel's, which is off unless asked for.

The browser app has the same day in a real browser (`browser_control/day.rs`, [ci.md](ci.md#the-browser-tests)): in Chromium,
over six rounds, the module's memory stayed at 20 to 21 MiB and the scripts' at 4 to 5, with one event stream open.

## Measured on 2026-12-29: the window of 0.16.0 beside that of 0.15.2 (Linux)

**Measured**, BIcraft's own numbers, on a Linux container of 4 cores and 15 GB: 0.15.2 (`af10cd9cb`) and the tree of branch
`claude/window-as-quick-016`, release builds, the same test files in both, seven runs of each in strict turns, nothing else running.
Milliseconds: the median, the range in brackets. The searches and the templates were timed in seven earlier turns of the same day, before
the change below, which they do not use.

| What you wait for | 0.15.2 | 0.16.0 | |
|---|---:|---:|---|
| Report of 20 visuals: opened to drawn | 459 (422–560) | 458 (419–474) | level |
| Its page turned, first time | 54 (53–58) | 56 (53–59) | level |
| Its page turned, again | 56 (54–59) | 56 (53–67) | level |
| A visual of it dragged: a frame | 1.56 (1.53–1.58) | 1.59 (1.54–1.84) | level |
| The same, released to drawn | 55 (54–57) | 55 (53–61) | level |
| The move undone | 55 (54–57) | 57 (54–61) | level |
| Table of 100,000 rows, a notch of the wheel: a frame | 1.20 (1.12–1.24) | 1.14 (1.10–1.22) | level |
| Search of the fields (1,800), a letter: a frame | 5.8 (5.0–6.4) | 5.7 (5.3–6.4) | level |
| Search of the commands, a letter: a frame | 5.8 (4.9–8.0) | 5.4 (5.2–6.1) | level |
| The 14 templates, each to its first page | 180–604 | 184–607 | level |
| Model view of 300 tables, panned: a frame | 7.0 (6.5–7.2) | 7.3 (6.3–7.4) | level |
| Data view of 1,000,000 rows, to its first rows | 235 (214–253) | 104 (101–144) | faster |
| Table of 1,000,000 rows, the thumb dragged far | 378 (355–397) | 179 (169–210) | faster |
| The same sorted by a text | 414 (378–534) | 212 (198–226) | faster |
| Line over 1,000,000 rows | 345 (331–389) | 361 (317–405) | level, 982 (921–1,145) before the change |
| Page turned just after opening 1,000,000 rows, the slowest of three | 59 (50–66) | 63 (60–80) | see below |
| The slowest frame meanwhile | 2.6 (2.3–3.8) | 6.4 (2.8–10.2) | see below |

Every other measure of the suites is level, at 100,000 and at 1,000,000 rows: typing in the formula bar, dragging a field, the Format pane,
the Power Query editor, scrolling a matrix, a chart and a slicer, the export to PDF. The pages rendered for a gesture are as many in both
versions: 2 to open, 5 for four pages turned and 8 for the same again,
1 for a move and 1 for its undoing.

**The browser app**, a built-in template in Chromium 1600 x 960, WebGL in software, a fresh context each time, 12 openings of 0.15.2 and 9 of 0.16.0
in turns (the server a development build): first drawing 398 ms (339–436) and 392 (370–470), the page settled at 2.88 s (2.66–3.09) and 2.90
(2.74–3.05). Its module, without `wasm-opt`: 22.68 MB (7.85 in gzip) and 22.86 (7.91).

**What was slower, and why.** The points of a line over a continuous axis were chosen from the store's codes, which the plan by blocks no
longer does: every row was numbered through a table of its values, then read again for each number of bins tried. Two lots corrected it on the
same day. The figures above are those of the branch measured; the tree of 0.16.0 has the correction of
[G1090](gaps-done.md#g1090-a-line-over-a-million-rows-was-three-times-slower-in-the-tree-of-0160-2026-12-29-closed-2026-12-29), with its own figures.

**What stays.** After a report is opened the engine makes, in the first quiet moment, what it knows of each column (its sum, its median, G952).
A page turned right then shares the processor with it: one frame of about 6 ms at a million rows, within the 16.7 of a screen. With one, two
or four threads it is the same, and without that work (`BICRAFT_FACTS=0`) it is 2.4.

**Memory.** Its own (`RssAnon`), the file of a million rows: 62 MiB once opened (78 in 0.15.2), 140 after the views (114), the rows' codes
being kept for the Data view, and 595 after the large visuals (539). Clicks, drags, keys and wheel drawn at random, over 20,000 rows: ten minutes on one
seed, twenty on two others, the suites' checks of accessibility set aside. It goes up and comes back, up to 832 MiB (855 in 0.15.2);
the medians of twenty minutes are of one size. On one seed of the three it rises for a quarter of an hour in both versions; on another it
is level. Threads (8 or 9) and open files (3) do not move.

## Where the time of a frame goes

`crates/ui/src/tests/frame_cost_tests.rs` (since 2026-12-24) times the two parts of a frame, the pass and the tessellation,
on six documents unlike each other, and counts the frames a window left alone asks for; the figures are in
[benchmarks-log.md](../history/benchmarks-log.md#where-the-time-of-a-frame-goes-2026-12-24). A change that makes frames cheaper is kept when it
holds on three of them and no other gets slower.

```text
cargo test --release -p bicraft-ui --lib frames_of_six -- --nocapture --test-threads 1
```

- `BICRAFT_FRAME_FULL=1`: the documents at the sizes of benchmarks-log.md (the gate's are smaller);
- `BICRAFT_FRAME_DOCS=sixty,rtl`: these documents only (`sixty`, `rows`, `tables`, `dax`, `rtl`, `refreshing`);
- `BICRAFT_FRAME_SHOTS=DIR`: each document drawn in software as PNG, still and at work. Two runs of one build give the
  same bytes, so two builds that do draw the same;
- `BICRAFT_FRAME_SECS=5`: each document at work for five seconds, for a sampling profiler. Keep the symbols and the frame
  pointers in the release build (`CARGO_PROFILE_RELEASE_STRIP=none`, `RUSTFLAGS="-C force-frame-pointers=yes"`).

The page in Arabic is drawn with the bundled fonts, which lack its letters: they are laid out as boxes, so the cost of
shaping real Arabic letters is not in the figures.

## The window by gesture: 0.15.2 and 0.16.0 (2026-12-29)

**Measured** on Linux (4 cores, 16 GB, no graphics card), release builds, nothing else running, 0.15.2 (`af10cd9cb`) and the tree of 0.16.0
with the correction below by turns, five runs each: `cargo xtask ui-speed --base af10cd9cb --runs 5 --same-suite`. Medians in
milliseconds, the range in brackets. BIcraft's own numbers only. The gestures are `crates/ui/src/tests/gesture_speed.rs`: a frame is
the pass and the tessellation, without a graphics card; the times go from the gesture to its result drawn.

| | 0.15.2 | 0.16.0 |
|---|---:|---:|
| The start screen, its first frame | 11.5 (11.2–11.8) | 11.3 (11.0–11.6) |
| A report opened, its page of 5 visuals | 137 (135–141) | 136 (135–141) |
| To a page of 5 visuals | 32.8 (31.8–35.0) | 35.4 (33.5–35.7) |
| To a page of 30 visuals | 45.5 (45.0–48.9) | 46.7 (45.9–47.7) |
| To a page of 100 visuals | 64.6 (63.4–66.8) | 64.6 (63.1–65.4) |
| The pointer over 100 visuals, a frame | 1.1 (1.1–1.1) | 1.2 (1.2–1.2) |
| The Format pane opened | 3.8 (3.8–3.9) | 4.0 (4.0–4.5) |
| The dark theme | 5.3 (5.2–5.5) | 5.6 (5.3–5.9) |
| The interface in French | 3.3 (3.2–3.4) | 3.5 (3.4–3.5) |
| The interface in German | 4.3 (4.3–4.5) | 4.6 (4.4–4.7) |
| A table of 100,000 rows under the wheel, a frame | 0.6 (0.6–0.6) | 0.6 (0.6–0.6) |
| Its slowest frame | 1.6 (1.5–1.8) | 1.9 (1.6–2.0) |
| A turn of the wheel, to the rows drawn | 30.5 (30.2–32.1) | 33.2 (32.3–34.6) |
| A matrix of 100,000 rows under the wheel, a frame | 0.6 (0.6–0.6) | 0.6 (0.6–0.8) |
| A turn of the wheel, to the rows drawn | 28.5 (26.6–30.1) | 27.3 (26.7–28.2) |
| The pointer over a line of 100,000 points, a frame | 1.1 (1.1–1.1) | 1.1 (1.1–1.1) |
| To a slicer of 50,000 members | 16.5 (16.4–18.1) | 16.6 (16.3–18.1) |
| A turn of its wheel, to the members drawn | 22.0 (21.9–22.6) | 22.1 (22.0–22.7) |
| A member picked, to the page drawn | 20.9 (20.5–22.5) | 22.6 (22.3–23.4) |
| A formula typed beside 200 tables, a frame | 1.2 (1.2–1.3) | 1.2 (1.2–1.3) |
| Its slowest frame | 5.4 (5.4–5.5) | 5.5 (5.3–5.6) |
| The Model view of 200 tables | 11.8 (11.5–16.6) | 11.7 (11.4–11.8) |
| The same panned, a frame | 2.6 (2.5–2.6) | 2.5 (2.5–2.6) |
| French: a report opened | 55.2 (52.9–56.7) | 55.0 (54.6–57.2) |
| French: the pointer over the page, a frame | 0.7 (0.7–0.7) | 0.7 (0.7–0.7) |
| French: the dark theme | 5.3 (5.2–5.4) | 5.3 (5.1–5.4) |
| French: the Data view | 4.2 (4.1–4.3) | 4.3 (4.1–4.4) |
| Arabic: a report opened | 52.0 (50.3–55.2) | 55.1 (50.0–56.1) |
| Arabic: the pointer over the page, a frame | 0.7 (0.7–0.7) | 0.7 (0.7–0.7) |
| Arabic: the dark theme | 5.7 (5.6–5.9) | 5.7 (5.7–5.7) |
| Arabic: the Data view | 5.6 (5.4–5.7) | 5.4 (5.4–5.5) |
| Japanese: a report opened | 40.5 (39.5–55.1) | 44.0 (39.9–52.4) |
| Japanese: the pointer over the page, a frame | 0.7 (0.7–0.8) | 0.8 (0.8–0.8) |
| Japanese: the dark theme | 4.1 (3.9–4.2) | 4.1 (4.0–4.2) |
| Japanese: the Data view | 4.4 (4.2–4.5) | 4.4 (4.3–4.5) |

The Arabic page is a report written in Arabic, read from the right, under an English interface: there is no Arabic catalogue.
The letters of Arabic and Japanese come from the system's fonts, as on the desktop.

With 1,000,000 rows (`a_million_row_report_stays_responsive`):

| | 0.15.2 | 0.16.0 |
|---|---:|---:|
| **A line over every row, to drawn** | 249 (241–257) | 259 (255–262) |
| A page tab, the median and | 34.7 (34.4–36.4) | 37.0 (36.2–41.8) |
| the slowest of three | 36.6 (36.3–38.5) | 52.8 (37.1–59.6) |
| Data view, to its first rows | 183 (176–186) | 82.4 (80.1–84.7) |
| A table's thumb dragged far, to the rows drawn | 280 (270–289) | 126 (117–153) |
| A table sorted by a text, to drawn | 295 (283–318) | 146 (142–149) |
| Memory at the end (MiB) | 181 (180–478) | 216 (214–602) |

**Combo charts with a legend, donuts and waterfalls** (`combos_donuts_and_waterfalls_are_drawn_and_drawn_again`, 2026-12-30, 100,000 rows, a page of eight; `af10cd9cb` and f3f5de412, three runs each by turns, `--same-suite`):

| | 0.15.2 | 0.16.0 |
|---|---:|---:|
| The page opened, to drawn | 59.4 (51.4–65.5) | 125 (115–144) |
| Opened again | 45.5 (42.8–59.7) | 75.8 (70.2–116) |
| Its data changed (the middle of three changes) | 63.5 (60.8–84.4) | 153 (136–161) |
| The pointer over it, a frame | 0.9 (0.9–1.0) | 1.1 (1.0–1.2) |

The difference is the donuts': 0.16.0 draws a slice for each detail (up to 1,000 here), 0.15.2 one for each member of the legend. Pages of one kind of chart, four on each, turned with their data at hand, median of three runs: combos 24 and 27 ms, of 500 products 40 and 41;
waterfalls 20 and 20, 37 and 37; donuts without details 20 and 21, 83 and 85; **donuts with details 21 and 28, of 500 products 47 and 166**. The window's frames do not wait for it: the page is made on its own thread. The pointer's 0.2 ms are in [G1091](../gaps-open.md#g1091-the-window-by-gesture-what-is-left-2026-12-29).

**What was slower, and is not.** A line over 1,000,000 rows took 280 ms (275–347) in 0.15.2 and **769 ms (720–1,047)** in the tree of
0.16.0, in a first comparison of five runs each; no other gesture passed a tenth and 2 ms a frame, or 50 ms. The plan by blocks chooses the points
of a continuous axis from the rows it evaluated, held as columns, where the evaluator before it took them from the codes of the column.
A profile gave 6 % of the time to the DAX and 65 % to that choice. Each step was then measured alone, reading the line's rows
(`visual.rows`, warm, builds without link-time optimization; 0.15.2: 108 ms):

| | ms |
|---|---:|
| Before | 640 |
| The values of an axis whose rows rise are told apart from the one before, no longer looked up among a million | 330 |
| A point is read once, not again for each number of bins tried (12 times) | 265 |
| The place of a value on the axis is taken from the value, no longer from what is written of it | 220 |
| It is taken as the value is numbered, and places that rise already are not sorted | 150 |

The answer is the same as those of 0.15.2 and of 0.16.0 before, and the page drawn the same to the pixel. The tests count work: values looked up
(`the_values_of_a_sorted_continuous_axis_are_not_looked_up`), points read (`a_point_is_read_once_however_many_bins_are_tried`).

**The desktop app itself**, under Xvfb with OpenGL in software, a page of 8 visuals over 1,000,000 rows, 4 starts of 0.15.2 and 5 of 0.16.0: the page with
its data 124 ms (121–130) and 121 ms (119–139) after the start; left alone for five seconds, no frame and at most 10 ms of processor in both; 230 and 239 MiB.
In the window's tests too, no gesture leaves a frame asked for without a reason.

### The browser app by gesture

The same machine and the same turns, headless Chromium drawn on the processor, through the control channel
(`the_page_by_gesture`, [ci.md](ci.md#the-browser-tests)), on 0.16.0 before the correction above. The times go from the request to the page at rest, the
channel's own time included.

| | 0.15.2 | 0.16.0 |
|---|---:|---:|
| Start: the browser opened to an answer | 581 (539–620) | 601 (589–688) |
| Start: the page at rest | 772 (734–841) | 803 (784–842) |
| A report opened, its page of 5 visuals | 1785 (1681–1983) | 1802 (1755–1950) |
| 30 visuals: the first time | 287 (285–345) | 311 (295–329) |
| 100 visuals: the first time | 379 (327–451) | 352 (330–418) |
| Rows: the first time | 252 (207–279) | 279 (260–313) |
| 5 visuals: again | 241 (221–257) | 242 (237–351) |
| 30 visuals: again | 286 (262–308) | 286 (266–333) |
| 100 visuals: again | 313 (301–329) | 331 (305–365) |
| Rows: again | 266 (243–304) | 274 (259–336) |
| The Data view | 95.8 (89.8–102) | 100.0 (93.5–110) |
| The Model view | 105 (90.2–111) | 105 (94.6–107) |
| The dark theme | 106 (95.9–111) | 115 (104–121) |
| A table of 100,000 rows: a frame of the wheel | 32.4 (30.4–32.8) | 33.0 (31.2–34.1) |
| 30 visuals: a frame of the pointer | 4.0 (3.7–4.7) | 4.3 (3.5–4.6) |
| 100 visuals: a frame of the pointer | 4.4 (4.1–5.2) | 4.5 (4.2–4.8) |
| The module's memory (MiB) | 44.1 (42.4–45.0) | 42.4 (41.6–43.8) |
| The scripts' memory (MiB) | 6.4 (4.6–16.8) | 6.4 (2.8–15.4) |

- **Its size:** 7.49 MB in gzip in 0.15.2 and 7.55 MB in 0.16.0, for a budget of 8.
- **An hour of these gestures**, once each, the two side by side: the module held 53.6 and 53.1 MiB after 30 minutes and as much after 60; the scripts 4 to 7.
  When they stop the page draws nothing.
- A frame of the wheel over the table took 33 ms of the page's thread in both versions; it takes less than half since, below.

### The browser app at the screen's rate (2026-12-29)

**Where those milliseconds went.** A browser has no thread that draws the page: the window's own thread draws it between two frames. A
profile of 60 frames of the wheel over a table of 100,000 rows (Chromium's sampler, names kept in the module, before the change):

| Part of a frame | Share |
|---|---:|
| Layers laid over one another, a page, a visual, its body, its grid | 56 % |
| What lies under each layer, copied for its text | 14 % |
| Texts: their glyphs filled and coloured | 6 % |
| Cells formatted | 5 % |
| Rules, backgrounds and the rest of the drawing | 10 % |
| The interface around the page, laid out | 4 % |
| Triangles and WebGL, the page's texture included | 3 % |

The rows came with the page or before they were needed: no frame waited for the server.

**Measured** on Linux (4 cores, 16 GB, no graphics card), headless Chromium drawn on the processor, the version before and this one by turns,
five runs each of `the_page_by_gesture`; medians of the runs in milliseconds, the range in brackets. The machine was slower that hour
than for the table above. "The slowest of twenty" is the frame that one in twenty passes.

| | Before | After |
|---|---:|---:|
| A table of 100,000 rows under the wheel, a frame | 41.1 (39.8–43.5) | 15.8 (15.2–16.3) |
| the slowest of twenty | 56.6 (50.8–58.3) | 21.7 (17.0–22.6) |
| A slicer of 500 members under the wheel, a frame | 12.2 (11.0–12.4) | 6.8 (6.7–7.1) |
| the slowest of twenty | 17.4 (15.2–17.9) | 9.0 (9.0–10.7) |
| One of 20 visuals resized, a frame | 52.2 (51.2–52.2) | 6.7 (6.1–6.8) |
| the slowest of twenty | 68.3 (62.7–76.7) | 30.6 (27.1–35.0) |
| The page zoomed by its slider, a frame | 5.0 (4.4–5.4) | 4.5 (4.3–5.2) |
| the slowest of twenty | 1,325 (1,260–1,497) | 6.7 (6.5–99.9) |
| 20 visuals under the pointer, a frame | 5.0 (4.7–5.8) | 4.8 (4.6–5.2) |
| 100 visuals under the pointer, a frame | 6.4 (5.4–7.5) | 6.4 (5.7–6.9) |
| 20 visuals: turned to again | 432 (406–474) | 412 (378–418) |
| The module's memory at the end (MiB) | 535 (534–535) | 224 (205–303) |

- A layer's clear pixels are passed over and its opaque ones copied; the others are computed as before (`lay_over`,
  `crates/render/src/canvas.rs`). The coverage of the texts drawn last is kept, 6 MiB at most (`crates/render/src/runs.rs`): under the
  wheel nearly every text was on the frame before. A table makes the tooltips of the rows it draws. The window gains by these too.
- The page's texture is sent what changed, and is not made again (`show_in`, `crates/ui/src/pages.rs`).
- While the page is zoomed its last picture is stretched, as in the window while its thread draws, and the page is drawn when the zoom
  has rested for 0.12 s. For who reads, a page more than 1.8 times larger than what is in sight of it is drawn whole at the size of the
  window and stretched, then its part in sight alone, with 15 % more on each side, at the density of the screen, once it rests 0.12 s
  (`near_part.rs`, `RenderOptions::part`); the editor's page is still drawn whole. A resize lays the page out again a fifth of the time at most; between two, the visual is stretched to its outline.
- The pictures of the renderer are the same to the bit: 1,590 of them, light, dark and in high contrast, at five scales, from right to
  left, with their hits and texts.

**The window**, `cargo xtask ui-speed --base 53bd5baa --runs 3 --same-suite`: 40 measures are marked faster, 9 slower. Milliseconds, 100,000 rows:

| | Before | After |
|---|---:|---:|
| A turn of the wheel over a table, to the rows drawn | 50.1 (48.1–53.8) | 38.1 (34.9–41.5) |
| A table's thumb dragged far, to the rows drawn | 69.5 (66.7–81.9) | 45.6 (44.0–47.9) |
| A page tab, the median | 54.9 (52.2–61.4) | 42.8 (42.7–51.4) |
| A page of 20 visuals | 67.5 (64.1–73.5) | 50.4 (49.2–52.4) |
| A visual resized, released to drawn | 52.5 (51.9–57.6) | 40.5 (36.3–41.9) |
| The same, the slowest frame of the drag | 6.3 (5.4–7.6) | 2.8 (2.3–4.1) |

What is slower is frames, none of them over 4 ms: the slowest one while a visual is scrolled (1.8 to 2.3 ms before, 3.2 to 4.0 now), probably the one that compares the
new picture with the last to send what changed; and the Data view in Japanese, 1.6 (1.6–3.2) to 3.9 (3.3–5.5), whose cause was not looked for.

**What the 36 MiB at the end of a report of 1,000,000 rows are** (`a_million_row_report_stays_responsive`, every allocation counted, two runs of each,
test profile): nothing the app holds. What is allocated then is 87 to 88 MiB in 0.15.2 and 76 to 79 now. The rest is memory freed that the C library
keeps, from 15 to 570 MiB from one run to the next of one build, and the program itself, of which 10 to 12 MiB more are read.
The desktop app has another allocator, and was the same in both versions (230 and 239 MiB, above).

## Not covered

See [gaps.md](../gaps.md) G70: the GPU and the OS event loop (kittest has neither), the row-by-row fallback's groups without a memory limit and View as's
2,000,000-row cap.
