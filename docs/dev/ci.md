# Continuous integration: the gate and the nightly path

`cargo xtask ci` is the gate a change must pass on Windows and on Linux, on a
contributor's own machine or on GitHub's runners. GitHub Actions runs the same steps in parallel jobs (`.github/workflows/ci.yml`),
and its test job also runs on macOS (`macos-latest`, Apple silicon).

## macOS

The maintainers have no Mac, and Apple's SDK licence rules out building macOS binaries on other
hardware, so macOS is built and tested only on GitHub's macOS runners: the `test (macos-latest)`
job of `ci.yml` on the public repository, and the macOS archives of `release.yml`
([releasing.md](releasing.md)). The tests that need Windows or Power BI Desktop skip there as they
do on Linux. By hand, the Intel command-line tool has run on a Mac (macOS 10.12, 2026-12-17);
the desktop app needs macOS 11, where its offscreen render ran but its window did not open
(wgpu's `Parent device is lost`; the OpenGL fallback since then has not run on a Mac, gap G133).

Locally, a check of the macOS targets catches Rust-level breakage (a `cfg(windows)` branch with no
macOS side, a Windows-only API) without a Mac:

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
cargo check --workspace --all-targets --all-features --target aarch64-apple-darwin
cargo clippy --workspace --all-targets --all-features --target aarch64-apple-darwin -- -D warnings
```

Crates with C sources (`aws-lc-sys`, the bundled SQLite of the tests) need a C compiler for the target,
which Windows and Linux do not have for macOS; `cargo check` links nothing, so pointing
`CC_aarch64_apple_darwin`, `CXX_aarch64_apple_darwin` and `AR_aarch64_apple_darwin` at a stub that
writes empty outputs is enough for the check. On 2026-12-02 both macOS targets checked and
clippy passed with no change to the code (measured, Windows host).
What the gate leaves out to stay near ten minutes runs nightly (`cargo xtask heavy`,
`.github/workflows/nightly.yml`). Neither runs `cargo xtask webcheck`, the web viewer's
screenshot regression check with Craft Anything: a local development aid, run on demand and
skipped without the tool ([webcheck.md](webcheck.md)), nor `cargo xtask idp-check`, the sign-in against
real identity providers ([auth.md](auth.md#checked-against-real-providers)). The corpus test (`bicraft-engine`,
`corpus`) runs in the gate but checks files only when `BICRAFT_CORPUS` names the pinned corpus
folder; `cargo xtask corpus verify|fetch` checks or downloads it ([corpus.md](corpus.md)).

### The desktop app in a real window (issue #29)

The test suite and the release smoke test's offscreen render never open a window, so the
0.8.0 abort of public issue #29 (the app ended while the native Open dialog was up: winit's
"tried to handle event while another event is currently being handled", then a panic in a
function that cannot unwind) passed every macOS check. Two macOS-only tests now start the real
app in a real window; elsewhere each prints a note and passes:

- **`macos_dialog`** (`apps/bicraft-desktop/tests/macos_dialog.rs`, `harness = false`: eframe
  needs the main thread), run with `BICRAFT_MACOS_GUI_TEST=1`. What aborts the app is the main run
  loop running for a moment in its default mode while a dialog blocks inside winit's handler, as
  AppKit runs it for a trackpad gesture: winit then delivers there the events it held back.
  Wake-ups, clicks, drags and the wheel do not do it (the test of 2026-12-16 only woke the loop,
  and 0.8.0's code passed it). The test makes that nested run itself. The AppKit calls need
  `unsafe` in Rust, which the workspace forbids, so it writes a small Objective-C library, builds it
  with the runner's `clang` and loads it with `DYLD_INSERT_LIBRARIES` into copies of itself: a timer
  that, every 100 ms while a file panel is up, runs the main run loop for 20 ms, a hundred times.
  Six copies, one after the other, each the app in the desktop's own shell (no settings file, no
  recovery journal) with the Retail template open: `open` (Cmd+O through eframe's `raw_input_hook`,
  never OS-level input), `save-as` and `folder` (New project) with the app's own dialogs, which must
  live through the hundred runs; then `open-blocking`, `save-as-blocking` and `folder-blocking`, with
  a blocking `rfd::FileDialog` called from the frame as in 0.8.0, which must end with SIGABRT and
  winit's message. A blocking dialog that lives fails the test: it would no longer see the issue. The
  log has a line for each copy, `ok` or `FAILED` and why; the three aborts in it are expected.
- **The release smoke test's window check** (`xtask/src/dist/smoke.rs`, `window`), run by
  `cargo xtask dist` on a macOS target with `BICRAFT_SMOKE_WINDOW=1`: the test cannot tell by
  itself whether the session can show a window, so the workflow says so. It saves the synthetic
  Retail template as a project, starts `bicraft --control 0` from the extracted archive with its
  token file in the scratch folder, then through `bicraft-cli ui --control FILE`: `ui.inspect`,
  `app.open`, `ui.wait`, `ui.screenshot` (a PNG), `ui.set` to the Model view and back to the
  Report view, `ui.inspect`. Each request must be answered within 120 s, the app must still be
  running at the end, and once stopped (SIGKILL) it must report that signal, not one of its own
  (an abort's SIGABRT). On failure its stderr stays in `window/bicraft-stderr.txt` of the
  scratch folder.

Where they run: the `test (macos-latest)` job of `ci.yml` runs `macos_dialog` in a step of its
own after the gate's tests (`BICRAFT_MACOS_GUI_TEST=1 cargo test -p bicraft-desktop --test
macos_dialog`; since 2026-12-29 `cargo xtask ci test --part apps --only …`, with the build of the tests; the step fails when a copy does not end as it must), and `release.yml` sets
`BICRAFT_SMOKE_WINDOW=1` on the `cargo xtask dist` step of its two macOS builds. In the gate's own
test run (nextest, or `cargo test`) `macos_dialog` lists one test and prints its note.

GitHub's macOS runners are virtual machines and may have no Metal device. When wgpu cannot
open the window, the app starts again with OpenGL by itself (`--renderer gl`, G133), so the smoke
test's window check also tries OpenGL with no change of its own; `macos_dialog` builds its own
window with wgpu and does not. When no renderer starts, the app ends with eframe's
`WGPU error: …` (and OpenGL's error), and both tests say "no GPU surface on this runner" so it is
not taken for a BIcraft bug. The library was tried by the maintainers on GitHub's Macs on 2026-12-25 with the
published archives: 0.8.0 aborts at the first nested run, 0.10.0 lives. `macos_dialog` as rewritten that day ran on
GitHub's Macs, Apple silicon and Intel, the same night: the app's three dialogs lived through a hundred runs of the loop each, and the three blocking ones ended
with SIGABRT and winit's message.

## The gate

```text
cargo xtask ci [lint] [test] [webui] [--part NAME] [--only FILTER] [--since BRANCH] [--no-nextest]
```

| Group | Steps |
|---|---|
| `lint` | `cargo fmt --check`, `conflicts`, `layers`, `docs`, `module-docs`, `temp-dirs`, `messages`, `assets`, `lang`, `profiles`, `cargo clippy --workspace --all-targets --all-features -D warnings`, `fuzz` (`cargo check --manifest-path fuzz/Cargo.toml --all-targets --locked`) |
| `test` | the workspace tests except the heavy ones, then the doctests |
| `webui` | `cargo check` of the browser app for wasm32 (skipped with a note without the target) |

Without a group, all three run, cheap steps first; the run stops at the first failure and prints
each step's duration. `conflicts` fails on a git conflict marker (`<<<<<<<`, a lone `=======` between
markers, `>>>>>>>` at the start of a line) in any file `git ls-files` lists, code included, except
`plan/` and binary files. `docs` also fails when a page for people (reached from the README, the first three doors of `docs/README.md`
or the user guide) has more than 300 lines, but for the list with reasons in `xtask/src/page_length.rs`. `module-docs` fails when a non-test module has no `//!` first
line or no valid `//! Role: <verb> <noun> […] [(<qualifier>)]` line (words from
`xtask/vocabulary.toml`, synonyms allowed), unless `xtask/map-undocumented.txt` lists it (the
modules without one when the step came, 2026-12-03); it also fails on an entry that no longer
applies, and on an item's `/// Role:` line with a word outside the vocabulary (it names the
closest allowed word). It reads the source text only (no build). `messages`
fails on an error's text with a run of spaces inside, a value shown as the program writes it (`{x:?}`) or a
path of the source, and on a message the window translates that the engine no longer writes
([translating.md](translating.md#the-engines-messages)); `cargo xtask messages --list` prints them all, to be read. `temp-dirs` fails on a direct call
of `std::env`'s `temp_dir` in any source file: a test or an example takes its folder from
`testsupport/tempdir.rs` (`TempDir`, or `TempPath` for one file) and the shipped code from
`bicraft_env::scratch`, whose guards remove it; the few exceptions, each with its reason, are in
`xtask/src/temp_dirs.rs`. `lang` fails
when a file of `crates/ui/lang/` does not read, lost or invented a parameter, holds a phrase that is
no longer in the code, a plural form its language has not or a control character, or when the
template and the French no longer match the code (`cargo xtask lang` writes them again); a missing
translation never fails it ([translating.md](translating.md)). `profiles` fails when a profile the tests use turns off overflow checks or
debug assertions (below). `fuzz` checks the cargo-fuzz targets on stable: `fuzz/` is a workspace of
its own that clippy does not reach, so a change to a reader's API or a version bump without its
`fuzz/Cargo.lock` once broke it unnoticed (2026-12-02). Measured on Windows with 3 build jobs: 1 s
when nothing changed, 10–15 s after an edit to `bicraft-opc` or `bicraft-engine`, 2 min 40 s and
about 1 GB of target dir on a first run (its dev profile differs from the root's, so it shares no
artifacts with clippy).

The tests run with [cargo-nextest](https://nexte.st) when it is installed, and with
`cargo test` otherwise (or with `--no-nextest`). nextest runs each test in its own process, in
parallel across all test binaries, so one slow binary no longer holds the others back. It does not
run doctests: the gate runs them with `cargo test --doc` after. Install the version CI uses:

```bash
cargo install cargo-nextest --version 0.9.150 --locked
```

`.config/nextest.toml` holds the profiles: `default` (local runs), `ci` (the gate: no fail-fast,
failures repeated at the end, a JUnit report in `target/nextest/ci/junit.xml`, a test killed
after five minutes, the five engine differential tests below after ten) and `heavy` (the
nightly path, twenty minutes).

### What changed first

On a computer, `cargo xtask ci` starts with the tests of the crates that changed, then those of the crates above them, then
the others (`xtask/src/first.rs`): a mistake shows in the first minutes. It is one run and an order: no test is left out.

- **What changed**: the files that differ from the nearest of `origin/main`, `main`, `origin/next` and `next`, those not committed
  among them. A file of no crate (`Cargo.lock`, `testsupport/`) names none; without git or these branches the order is nextest's own.
- `--since BRANCH` for work that comes from another branch, an integration one say: from `main`, all that it holds would count as changed.
- **How**: a copy of `.config/nextest.toml` with two `priority` settings before its own, in the target folder.
- `--only 'package(bicraft-scan)'` runs the tests of a nextest filter alone, with the gate's settings and build, and no doctest.
- `cargo test`, without nextest, has no such order.

### The tests in parts

GitHub's machines share the tests of each system out (`.github/workflows/tests.yml`, called by `ci.yml`), five parts side by side:
`cargo xtask ci test --part NAME`, the parts being in `xtask/src/parts.rs`.

| Part | Packages |
|---|---|
| `engine-1`, `engine-2` | the tests inside `bicraft-engine`, every other one each |
| `engine-tests` | `bicraft-engine-tests` |
| `apps` | the crates above the engine, `bicraft-scan`, `xtask`; the doctests; on macOS the window test |
| `rest` | every crate no other part names, so a new one too |

- **Each part compiles its own crates** and those below them. One build archived for all would have every machine wait for the whole build
  first, which is the longer half on Windows and macOS. No part compiles the engine twice at once, which took more than 15 GB here.
- **Quick** (2026-12-31): a pull request has the lint, wasm and Linux jobs only, 8 machines for 23 and about 20 minutes; so has a run started
  by hand with `quick` (`gh workflow run ci.yml -f quick=true`). They are the same tests. Windows, macOS and the MSRV run for what becomes a version: the pull request of a
  `publish/...` branch, a push to `main`, a run by hand without `quick`. A change that touches files, windows, installation or another matter of one system is run whole by a maintainer before it is merged.
- **The same tests.** `cargo` turns on the features that the packages it builds ask for, so a part alone would compile its crates with fewer
  and lose the tests behind them unseen. The step asks `cargo tree` what the whole workspace turns on and names what is missing; it fails when it cannot.
  Tests of `xtask` hold the rest: no package in two parts, one part of everything else, all the slices, the workflow's list equal to `PARTS`.
- **The checks keep their names.** `test (ubuntu-latest)`, `test (windows-latest)`, `test (macos-latest)` and `MSRV (ubuntu-latest)` protect `main`.
  Each is now a job of a few seconds that is green only when all its parts passed: failed, cancelled or skipped, it is red. It always runs, since a
  skipped check counts as passed.
- **By hand**, the whole: `cargo xtask ci test`, as before.

### From Windows with WSL (optional)

A contributor on Windows who has WSL can run the Linux gate there: `cargo xtask wsl [ci|test|layers|heavy]`
runs that xtask command inside its Ubuntu distro (with `cargo` installed), with a Linux-side
target dir (`~/target/bicraft`, or `$BICRAFT_WSL_TARGET_DIR`); on Linux it runs the command
locally. Nothing requires it: the GitHub jobs run the same gate.

That target dir is shared by every checkout that runs `cargo xtask wsl ci`, and cargo
records a workspace's sources relative to its root, so a test binary built from another checkout
can be reused unchanged; its `env!("CARGO_MANIFEST_DIR")` then names the other checkout. On
2026-11-24 the xpress9 tests read `tests/vectors/manifest.txt` from a deleted merge checkout and
failed with `NotFound` (a run of the crate alone, which rebuilt it, passed). Run the WSL gate from
the main checkout only, or give another checkout its own `BICRAFT_WSL_TARGET_DIR`, and clear the
Linux-side target dir if such a failure appears.

`bicraft-view`'s `the_agent_needs_its_token_and_cannot_be_a_web_page` once failed with a broken pipe and passed on a
rerun (2026-11-23).

## Build profiles

Most of the test time is spent in the storage engine, the DAX evaluator, the scan kernels and
the codecs, which are many times slower unoptimised: the engine's differential tests took over
20 minutes each at `opt-level = 0`, about 90 s at 1. The root `Cargo.toml` builds dev and test
code with `opt-level = 1` for the workspace and `opt-level = 2` without debug info for
dependencies (compiled once, then cached), and keeps line tables (`debug = "line-tables-only"`)
so panics and backtraces still name the file and line. The crates above the engine whose tests
are not compute-bound (`bicraft-ui`, `-cli`, `-mcp`, `-lsp`, `-view`, `-controller`, `-auth`, `-http`,
`-desktop`, `-web`, and `xtask`) stay at `opt-level = 0`, where their build costs more than their tests,
and so does `bicraft-tsbuild`, whose build is swc's generic code. `bicraft-ui` went from 1 to 0 on
2026-12-23 ([Timings](#where-the-build-and-test-time-goes-2026-12-23)); a hand-run dev build of the
app draws its interface more slowly for it (`--release` for a session of real use).
Thin local LTO is off (`lto = "off"`) and a crate is cut into 8 parts instead of 16
(`codegen-units = 8`) since 2026-12-23: a third less processor time for the engine's library
([What the build spends](#what-the-build-spends-2026-12-23)). With incremental builds, which cargo cuts
into 256 parts, a small edit then compiles a larger part again: set
`CARGO_PROFILE_DEV_CODEGEN_UNITS=256` to work that way. Procedural macros and `syn` build at
`opt-level = 0`: only the compiler runs them. The release profiles have their own settings and are
unchanged.
Optimising only the compute crates (engine, scan, DAX, codecs) is not enough: the reference
evaluator's hot code also runs in the model and data crates, and those tests then took over five
minutes. `opt-level = 2` for the engine as well brought its tests from 100 s to 62 s, for a
slower build of the largest crate; not taken. Full debug info for a debugger:
`CARGO_PROFILE_DEV_DEBUG=true`. The GitHub Windows test job builds with `CARGO_PROFILE_DEV_DEBUG=0` (no PDBs to write).

**Debug assertions and overflow checks stay on.** The never-crash rules (AGENTS.md §3) rely on
the tests panicking on an arithmetic overflow and on `debug_assert!`. `cargo xtask ci`'s
`profiles` step reads the root `Cargo.toml` and fails if the `dev` or `test` profile, or one of
their package overrides, sets `overflow-checks` or `debug-assertions` to anything but `true`, or
makes them inherit another profile; a unit test of xtask checks at run time that an overflow
panics in a test build.

## Tests on a busy machine

The gate shares its machines, so a test must not take a busy machine for a fault (gap G600):

- **Wait for the event**, never for a time: the server's own gauges say that a query runs
  (`bicraft_concurrent_reads`) or that a call waits (`bicraft_tool_calls_queued`); a file in
  `.bicraft-tmp` that an upload has arrived. The limit on such a wait only catches a hang: give it a minute.
- **Move the clock**: what a server closes after a while without use is measured by
  `HttpConfig::idle_clock` when a test gives one, which moves only when told to.
- **Not for the disk**: a save waits until the disk has what it wrote, which no test can see and which macOS and Windows make slow.
  `cargo xtask ci` sets `BICRAFT_TEST_UNSYNCED`, with which `bicraft_env::files::sync` returns at once in a build that has the feature
  `unsynced-tests`; only tests ask for it (a test of `xtask` holds that), and no published program has it.
- **Nothing of the user's**: `cargo xtask ci` turns off the caches kept from one session to the next
  (`BICRAFT_TABLE_CACHE`, `BICRAFT_AGG_CACHE`), which a slow load fills; a test run by hand that counts loads
  names a folder of its own (`Session::set_kept_folder`).
- **A minute for each visual**: a visual evaluated for more than five seconds shows its refusal instead of its
  data, which a test then compares. `cargo xtask ci` sets `BICRAFT_VISUAL_SECONDS=60`; a run by hand on a busy
  machine does the same.
- **One limit per server** in a test of several limits, the others left wide.
- **A limit on a computation's time** goes through `testsupport/pace.rs`: over its budget, the
  computation is done again beside a fixed piece of work, which says how many times slower than a quiet machine
  this one is just then, and the budget is that much longer. The time that follows the square of an
  input's size is over it all the same (30 times the budget was refused on a machine 33 times slower).

## The tables of a second session

A project opened again reads its tables from the folder that keeps them
([storage-engine.md](storage-engine.md#tables-kept-between-sessions-cratesenginesrcpreview_keptrs-2026-12-23-g270)) instead of loading them. With
`BICRAFT_TABLE_READ_BACK=1`, every table a session takes in (loaded, computed, queried, given by a test) is written as a file
of that folder is, read back, and used so; nothing is put on the disk. Any test runs so:

```sh
BICRAFT_TABLE_READ_BACK=1 cargo test -p bicraft-engine
```

`cargo xtask heavy` runs all those of `bicraft-engine` and `bicraft-engine-tests` this way each night.

## The engine's work, counted

A machine that builds and tests other things at the same time says nothing true of a query's time, so no
time is a gate. What the DAX evaluator does for a query does not depend on the machine: the test `work_counts`
of `bicraft-engine-tests` (`crates/engine/tests/work_counts/`), a part of the ordinary suite, counts it for
63 questions and compares it with a reviewed file, `counts_by_blocks.txt`. With the old evaluator (`BICRAFT_BATCH=0`) the file is `counts.txt`: the two do not read the same rows as often.

- **The questions**: the 22 of the engine bench and two more on its sales star, and those of three models drawn from
  a seed ([benchmarks-log.md](../history/benchmarks-log.md#data-nobody-tuned-for-2026-12-23)): a survey with a many-to-many
  relationship and many blanks, orders with three tables of facts, timesheets with a parent-child table, the last two over
  calendars of 47 and 35 years. 200,000 rows each,
  loaded from CSV files, saved and opened again. Each is asked from cold caches.
- **When the drawing changes** (`xtask/src/engine_unseen/models.rs`), the questions of the drawn models are written again
  for the names and values now drawn, one for one, and counted. First count the former questions over the former drawing with
  the engine of the day: what goes up there is the engine's, the rest is the data's.
- **The counts**: `scans` started, `passes` over a column, `blocks` of 2,048 rows and `values` read from columns (the
  scan kernels, `crates/scan/src/count.rs`), `rows` scanned for the evaluator, its `steps`, the rows it took
  `one_by_one` (`dax.evaluate {detail: true}`: [mcp.md](mcp.md)) and the `bytes` allocated. `fast` or `general` before
  them says whether a fast path answered or the evaluator row by row (over 512 rows one by one).
- **Red**: over a tenth more than the file for any count (and over a few blocks, 4,096 rows or 32 KiB, which say
  nothing), or `general` where the file says `fast`. The message has the question, each count before and after, and the
  command that accepts them. A question that costs less is only told: accept it too, so that the gain is kept.
- **Accept**: `cargo xtask work-counts --accept` writes the file; the commit says why a count grew. A new question is
  its two lines in the file, name and DAX, then that command.
- **The same everywhere**: the scans run on the thread that asks (`bicraft_scan::set_threads(Some(1))`), so
  neither the machine's processors nor the other tests change a count. What only happens on several threads is thus not
  counted: a loop cut into worse parts, a lock waited for.
- **Nothing in a release**: the kernels count under the feature `count-work` of `bicraft-scan`, which only this
  package turns on; without it the hooks are empty functions. The evaluator's counts are kept by the query detail, one
  test of an option when nobody asks for it.

The test takes 3 s on 4 cores and 11 s on one (development build, Linux, 2026-12-24, one run each).

What counts do not see, the same work done by slower code, the processor's instructions show: `cargo xtask work-counts
--instructions` builds the same test optimised, runs it under valgrind's callgrind and compares each question's
instructions with `instructions.txt`, with the same tenth. `cargo xtask heavy` ends with it. It takes some six minutes
beyond the optimised build (Linux, 4 cores, one run). It needs Linux and
valgrind, and says so and passes without them; the file names the compiler and the processor family it was counted
with, and instructions of others are not compared: accept it again (`--instructions --accept`) when the
toolchain of CI moves.

It was seen red on three commits of 2026-12-24 taken back one at a time: 748d80a8 (a grouping through a many-to-many
relationship is one scan: 1 scan became 18, on 4 questions), 7c7b35bc (one row of a large table is a grouping: 17
scans became 31) and c2775f18 (a blank in an imported column: 1 scan became 104, and a rank took 32 times the
steps). The last two no longer revert alone: their condition was put back by hand.

## Every page, by both engines

Until the evaluator leaves the product ([batch-evaluation.md](batch-evaluation.md#what-to-do)), what a page shows is compared
between it (`BICRAFT_BATCH=0`) and the plan by blocks, visual by visual: `pages_both_ways_tests` of `bicraft-engine-tests`, and
`direct_query::agg_tests::pages_tests` of `bicraft-engine` for tables read from a source (`testsupport/both_engines.rs`).

- **How.** The switch is read once by a process and a visual is evaluated on several threads, so the test runs itself twice, a process for
  each engine, and compares what they wrote: each visual of the snapshot, whole (values, order, formats, colours, bars, icons, totals,
  subtotals, sparklines, errors). Two doubles may differ by their last digits (1e-12 of their size), whole numbers may not. The process of
  the plan also fails when anything in it asks the evaluator (`BICRAFT_OLD_CALLERS`).
- **What.** The built-in templates, the recipes of the corpus, the reports of the guide and of the examples, the projects and files of the
  fixtures, the pages that SQL works out, the twelve businesses, and pages drawn from a seed. As opened, for some of them saved as a PBIP
  folder and as a PBIX, opened again and refreshed, then after each kind of gesture: slicers, clicks, drills, sorts, bookmarks, cards of the
  Filters pane, a window of rows, records, drill-through, tooltips; filters of a page, roles, and an edited measure.
- **Not a difference.** What the evaluator gives up (more than 20,000 combinations) and the plan answers: counted apart.
- **The gate** does each gesture once a page, on three pages of a report: some 41 s on four cores, and 25 for the source.
- **Other reports**: `BICRAFT_BOTH_FILES=FOLDER` draws the `.pbix` and `.pbip` files of a folder too, `BICRAFT_BOTH_CASE=TEXT` those whose
  name contains a text, `BICRAFT_FUZZ_SEED` and `BICRAFT_FUZZ_CASES` other drawn pages; `BICRAFT_BOTH_SHOW=N` prints N differences, with
  the fields, measures and filters of each visual.

## The nightly path

```text
cargo xtask heavy [--list | --filter-out | --part N/M]
```

`cargo xtask heavy` needs cargo-nextest. The workflow shares it out between three jobs on each system (`--part 1/3` and `2/3`: the long
runs, dealt in turn; `3/3`: the rest), for one job of two hours was cut before its end. It runs:

1. **The heavy tests**, left out of the gate (`xtask/src/heavy.rs`, `HEAVY`). A test goes there
   only when it is a bigger variant of a behaviour that a gate test still covers. Four today:
   `tests::speed_ui_tests::a_million_row_report_stays_responsive` (`bicraft-ui`), the UI speed
   scenarios over a 1,000,000-row report, about 20 s; the gate runs the same scenarios over
   100,000 rows (`a_large_report_stays_responsive`, about 5 s). Both run alone under nextest
   (`threads-required = "num-cpus"`); [ui-perf.md](ui-perf.md) has their budgets and numbers.
   The three others open about 500 dialogs, views, panes and menus of the app in the seven languages
   and the three themes ([design.md](design.md#every-surface)):
   `tests::every_surface_ui_tests::every_surface_in_every_language_and_theme_in_the_smallest_window`,
   `tests::every_surface_ui_tests::every_surface_in_every_language_and_theme_in_a_large_window` and
   `tests::every_surface_ui_tests::every_surface_in_every_language_and_theme_at_150_percent`, three to four
   minutes each on 4 cores; the gate opens each once, in about 35 s a size.
   Measured on 2026-11-04, only five tests were genuinely heavy: the engine's differential
   tests on 3,000- and 30,000-row models (`storage_tests::storage_engine_matches_the_reference_*`,
   `mem_tests::topn_over_a_grouping_{by_ranges,under_small_caps}_gives_the_same_rows`), over 20
   minutes each unoptimised. No smaller gate test covers their paths (sorted runs, dirty data,
   groupings answered by ranges under small caps), so moving them would drop coverage: they stay,
   and since 2026-12-23 the gate runs the same checks on less data (rankings over 300 products
   instead of 1,000; 10,000 sales instead of 30,000, with the caps and ranges in proportion),
   6 to 9 s each instead of 65 to 69, and the long runs below keep the full size.
2. **Long runs** (`LONG_RUNS`): gate tests whose loops take their size from the environment, run
   again with about ten times the gate's iterations. The gate keeps running each at its usual
   size.

| Package | Tests | Nightly setting (gate default) |
|---|---|---|
| `bicraft-abf` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=150000` (15000) |
| `bicraft-dax` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=400000` (40000 and 30000) |
| `bicraft-layout` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=6000` (600) |
| `bicraft-mcp` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=20000` (2000) |
| `bicraft-metadata` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=60000` (6000) |
| `bicraft-opc` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=500000` (50000 and 30000) |
| `bicraft-pbir` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=6000` (600) |
| `bicraft-pbix` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=30000` (3000) |
| `bicraft-sqlite` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=150000` (15000) |
| `bicraft-tmdl` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=100000` (10000) |
| `bicraft-tmsl` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=200000` (20000) |
| `bicraft-vertipaq` | `fuzz_smoke` but `waiting_columns` | `BICRAFT_FUZZ_SMOKE_ITERS=500000` (50000) |
| `bicraft-vertipaq` | `fuzz_smoke`'s `waiting_columns`, each input of which stands for up to 400,000 rows | `BICRAFT_FUZZ_SMOKE_ITERS=1500` (150) |
| `bicraft-xpress9` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=100000` (10000 and 8000) |
| `bicraft-auth` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=300000` (30000) |
| `bicraft-bpa` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=60000` (6000) |
| `bicraft-controller` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=100000` (10000) |
| `bicraft-data` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=30000` (1500 to 20000) |
| `bicraft-engine-tests` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=6000` (600 to 3000) |
| `bicraft-locale` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=400000` (40000) |
| `bicraft-render` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=15000` (3000 and 1500) |
| `bicraft-scripts` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=300000` (30000) |
| `bicraft-tsbuild` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=15000` (1500) |
| `bicraft-web` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=200000` (20000) |
| `bicraft-engine` | `storage_fuzz::storage_fuzz_matches_the_reference_evaluator`, `aggs_tests::aggregations_fuzz_matches_the_fact`, `percentiles_tests` (percentiles, deviations, sums of doubles and running totals, to the bit) | `BICRAFT_FUZZ_CASES=2400` (240, 120 and 240) |
| `bicraft-engine` | `same_tests` (every fast path, a saved and reopened model, a visual's rows made every way, a continuous axis' points, DirectQuery over the fake server) | `BICRAFT_FUZZ_CASES=2400` (240, 96, 60, 48 and 72) |
| `bicraft-scan` | `seams_tests` (the comparisons with plain loops, every cut and every way drawn at random) | `BICRAFT_SEAM_DRAWS=40` (2) |
| `bicraft-engine` | `batch::seams_tests` (random questions answered the same wherever the loops are cut, and stopped in the middle) | `BICRAFT_FUZZ_CASES=3000` (240, 240, 120 and 96) |
| `bicraft-engine` | `batch::hostile_tests` (questions made of any pieces, functions given anything: an answer or an error in words, [fuzzing.md](fuzzing.md#hostile-questions-the-plan-by-blocks)) | `BICRAFT_HOSTILE_CASES=20000` (600 and 400) |
| `bicraft-engine` | `batch::seams_tests::the_plan_answers_the_same_wherever_its_loops_are_cut` over tables of 140,000 rows, which cross the program's own sizes, on one thread and on 2, 3 or 7 | `BICRAFT_FUZZ_ROWS=140000` `BICRAFT_FUZZ_CASES=240` (not in the gate) |
| `bicraft-engine` | the random comparisons of the plan by blocks over their own models, asked under drawn cuts ([how](storage-engine.md#the-cuts-drawn-at-random-2026-12-28-g919)) | `BICRAFT_FUZZ_CUTS=2` (not in the gate) |
| `bicraft-engine` | the random comparisons of the plan by blocks, and `batch::limits_tests`, with the sizes that ship ([how](storage-engine.md#the-sizes-that-ship-2026-12-29-g1060)) | `BICRAFT_REAL_LIMITS=1` `BICRAFT_FUZZ_SEED=10600001` `BICRAFT_FUZZ_CASES=960` (240, with sizes lowered) |
| `bicraft-engine` | the same comparisons over sales of 140,000 rows, of up to 20,000 products and tags, a question left out past 20 s | `BICRAFT_REAL_LIMITS=1` `BICRAFT_FUZZ_SEED=10600002` `BICRAFT_FUZZ_ROWS=140000` `BICRAFT_FUZZ_MEMBERS=20000` `BICRAFT_FUZZ_CASES=48` (not in the gate) |
| `bicraft-scan` | `distinct::tests::rows_past_what_is_held_at_once_are_in_their_groups` past the 33,554,432 rows held at once | `BICRAFT_SCAN_ROWS=34000000` (40000) |
| `bicraft-engine` | `same_tests::every_fast_path_answers_as_the_general_evaluator` over the seven random models the gate leaves out | `BICRAFT_FUZZ_SEED=1514012673` `BICRAFT_FUZZ_CASES=84` |
| `bicraft-engine`, `bicraft-engine-tests` | every test, the random comparisons at the gate's size, on tables written as the folder of kept tables has them and read back ([below](#the-tables-of-a-second-session)) | `BICRAFT_TABLE_READ_BACK=1` (unset: tables as loaded) |
| `bicraft-engine` | `cells_tests::composite_cells_agree_with_the_cells_one_by_one` | `BICRAFT_FUZZ_CASES=800` (160) |
| `bicraft-engine` | `unseen_tests::unseen_answers_match_the_general_evaluator` and `unseen_blank_members_match_the_rows` (the answers of the [unseen-data bench](../history/benchmarks-log.md#data-nobody-tuned-for-2026-12-23), never its times) | `BICRAFT_UNSEEN_MODELS=17`, `BICRAFT_UNSEEN_ROWS=2000` (2 models of 300 rows) |
| `bicraft-engine-tests` | `pages_both_ways_tests` ([every page, by both engines](#every-page-by-both-engines)) | `BICRAFT_BOTH=all` (unset: each gesture once a page), `BICRAFT_FUZZ_CASES=36` (6) |
| `bicraft-engine` | `pages_tests` (the templates over a source) | `BICRAFT_BOTH=all` (unset: four templates, each gesture once a page) |
| `bicraft-engine-tests` | `undo::tests` (random sequences of every command, undone and redone) | `BICRAFT_FUZZ_CASES=1095` (56; 219 give each command that changes the session a sequence) |
| `bicraft-data` | `m::tests_same` (CSV, Parquet, JSON and Excel files read packed and value by value) | `BICRAFT_FUZZ_CASES=6000` (200, and 150 each for the others) |
| `bicraft-engine-tests` | `merge::pairs` (random pairs of changes to one project, merged both ways round) | `BICRAFT_FUZZ_CASES=1200` (120) |
| `bicraft-engine` | `rls_large_tests` (readers held to roles on three large models, against the same models without the hidden rows) | `BICRAFT_RLS_ROWS=30000000` (2100000) |
| `bicraft-engine-tests` | `chains_tests::generated_files_survive_chains_of_conversions` (generated models and reports through every file kind and back, edited in between) | `BICRAFT_GENERATED_CASES=3000` (200) |
| `bicraft-engine-tests` | `two_programs_tests::no_order_of_two_programs_and_git_loses_what_was_saved` (two programs and Git on one file, each program stopped at drawn steps of its saves) | `BICRAFT_FUZZ_CASES=1000` (40) |
| `bicraft-engine` | `storage_tests::storage_engine_matches_the_reference_*`, `mem_tests::topn_over_a_grouping_*`, `export_data::tests::an_export_sorted_by_a_value_past_the_grouping_caps_writes_its_first_rows` | `BICRAFT_RANK_PRODUCTS=1000` (300), `BICRAFT_TOPN_ROWS=30000` (10000), `BICRAFT_EXPORT_ROWS=30000` (3000) |
| `bicraft-engine-tests` | `schemas_tests` (every file the commands, the formatting catalogue and the templates write, against the published JSON schemas) | `BICRAFT_SCHEMA_RUN=all` (unset: a sample) |
| `bicraft-engine` | `odd_calendars_tests` (every time function over six models, against rows made from the reference) | `BICRAFT_CALENDARS=all` (unset: one question of five, two of the five ways to answer) |
| `bicraft-scan` | `kernel_tests::kernel_matches_a_naive_loop_on_random_shapes` | `BICRAFT_KERNEL_CASES=640` (64) |
| `bicraft-ui` | `speed_ui_tests::random_input_keeps_the_window_responsive` | `BICRAFT_UI_SOAK_ACTIONS=1500` (150) |
| `bicraft-desktop` | `a_window_open_for_days_holds_no_more_than_on_the_first` (`tests/long_day.rs`: files, edits, a source and a disk that fail, the clock, from a seed) | `BICRAFT_DAY_ROUNDS=60` (6) |

`BICRAFT_FUZZ_SEED=N` runs other cases of each comparison above that draws them (`BICRAFT_UNSEEN_SEED` for
`unseen_tests`). On 2026-12-24 each ran whole with its default seeds and three others.

`--list` prints both lists; `--filter-out` prints the nextest filter of the gate's tests (every
test but the heavy ones), which the MSRV job uses. A failing long run prints its seed or saves
its input as the gate's run does (docs/dev/fuzzing.md); replay it with the same variables.
The long runs share the gate's build (`--workspace` with a package filter), so after the
gate only the runs themselves take time: about four minutes on Linux (205 s of tests plus a few
seconds per run). The ten
`fuzz_smoke` rows added on 2026-12-23 take about five minutes more, `data` (138 s) and `engine` (72 s) most
of it (measured on 4 cores shared with two fuzzers). `undo::tests` takes about four minutes (256 s on 4
cores, 2026-12-24), and 12 s in the gate.

3. **The desktop app's screenshot tests** (`gpu-tests`, gap G202 in
   [history/gaps-done.md](../history/gaps-done.md)): about 130 tests of `bicraft-desktop` that draw
   the window with wgpu and save PNGs (`BICRAFT_DESKTOP_SHOTS=DIR`). They need a wgpu adapter (a
   GPU, or a software one such as WARP or lavapipe), so the step builds them first (a build
   failure fails the run), then runs `tests::gpu_adapter_probe` alone: when it fails, the step
   prints `gpu-shots: skipped, no GPU adapter` and the closing line says the step was skipped,
   not passed. Otherwise it runs them all, eight at a time (the `wgpu` test group of
   `.config/nextest.toml`, which a run by hand gets too): on 2026-12-19 (Windows) twenty at once
   made the same two tests time out waiting for wgpu's frame in three runs out of three (they
   passed alone), and eight at a time ran all 134 in 236 s; the whole step took 4 min 12 s once built
   (measured). That is more than the gate's budget allows, so they run here and not in
   `cargo xtask ci`. The build is the heavy run's but for `egui_kittest`'s `wgpu` feature and
   the crates that use it. Before G202 nothing ran them: 16 of 133 had gone stale over a month
   of UI changes without anyone seeing it.

First run (2026-11-04, Linux): every long run passes except `bicraft-tmdl`'s `tmdl_read` at
`BICRAFT_FUZZ_SMOKE_ITERS=100000`: input #42697 (deterministic: the generator is seeded by the
target name) gives a model whose TMDL, once written, does not read back (`expected an object
type or property name`), a writer round-trip bug the gate's 10,000 inputs do not reach. Replay:
`BICRAFT_FUZZ_SMOKE_ITERS=100000 cargo test -p bicraft-tmdl --test fuzz_smoke`. Left to the TMDL
work; the nightly job stays red until it is fixed.

The nightly workflow also runs the whole gate on the latest stable Rust, so a new release's
lints show up there before CI's pinned toolchain is bumped. It runs at 02:17 UTC on main and on
demand (Actions > Nightly > Run workflow).

## The browser tests

`apps/bicraft-cli/tests/browser_control.rs` runs the browser app in real browsers, Chromium, Firefox and
WebKit, with no GPU and no Node, and no display but for WebKit: `bicraft-cli view` and `bicraft-cli serve` driven
through the UI control channel; real key presses and the page's elements ([webui.md](webui.md#screen-readers)); the
keys a browser has a use for too; the clipboard both ways; a report framed by a page of another origin that renews
its token ([embedding.md](embedding.md#renewal-in-the-frame)), and an embedded report whole, from the guide's own
page (`browser_control/embedding.rs`); its figures under two roles beside those of `bicraft-cli dax-query`, and
what each role hides looked for in the page, in what the page was sent and in its exports
(`browser_control/figures.rs`); two editors and five readers of one report for a day, each in a browser of
their own behind a proxy that signs them in and can lose the network (`browser_control/editors.rs`;
`BICRAFT_EDITOR_ROUNDS`, 150 by default); one page left open for days, its files opened, edited and closed, its
network cut (`browser_control/day.rs`; `BICRAFT_DAY_ROUNDS`, 6 by default). Each test is there once per browser (`chromium::…`, `firefox::…`,
`webkit::…`). All are ignored by default, because they need a `bicraft-cli` built with the app embedded and the
browsers:

```sh
cargo install wasm-bindgen-cli --version <the one in Cargo.lock> --locked --root "$TOOLS"
BICRAFT_WEBUI_TOOLS="$TOOLS" cargo xtask webui              # <target>/webui
export BICRAFT_WEBUI_DIR="$PWD/target/webui"                # embedded at build time (absolute)
export BICRAFT_CHROMIUM=/usr/bin/google-chrome
export BICRAFT_FIREFOX=/usr/bin/firefox BICRAFT_GECKODRIVER=/usr/bin/geckodriver
export BICRAFT_WEBKIT_DRIVER=/usr/bin/WebKitWebDriver       # needs a display: xvfb-run -a before cargo (Firefox too where it finds no WebGL without)
export BICRAFT_BROWSER_REQUIRED=chromium,firefox            # a missing one fails, never skips (1: all three)
cargo test -p bicraft-cli --test browser_control -- --ignored --test-threads 1 [firefox::]
```

`the_page_by_gesture` (`browser_control/gestures.rs`) times what the hand waits for and prints it ([ui-perf.md](ui-perf.md#the-window-by-gesture-0152-and-0160-2026-12-29)):
`BICRAFT_BROWSER_CLI=PATH` has it measure another build of `bicraft-cli`, `BICRAFT_GESTURE_OUT=FILE` saves the measures,
`BICRAFT_GESTURE_MINUTES=60` goes on for an hour and tells the page's memory each minute.

`the_first_click_counts` (`browser_control/clicks.rs`, G1224) clicks a report's button, a slicer's item, a chart's column and a
table's cell with a mouse and a finger that do not wait for the page, on the machine as it is and with the page's thread six times
slower, and tells how many clicks were lost or counted twice: `BICRAFT_CLICK_ROUNDS` times each, 2 by default. In Chromium alone.

A test whose browser is not named by its variable prints a note and passes. Chromium is driven through its
DevTools protocol (`browser_control/cdp.rs`), the others through WebDriver (`browser_control/webdriver.rs`), which
`geckodriver`, WebKitGTK's `WebKitWebDriver` (Ubuntu's package `webkit2gtk-driver`) and macOS's `safaridriver`
answer. Firefox without `geckodriver` runs the three tests of the control channel alone. The builds of Firefox and
WebKit that Playwright distributes speak protocols of their own, not WebDriver: use the browsers' releases.

Chromium draws WebGL on the CPU (`--use-angle=swiftshader`) and runs without its sandbox, which a
container does not allow. `BICRAFT_BROWSER_SHOTS=<DIR>` keeps the screenshots. Measured on 2026-12-24 on 4 cores
(Linux): the bundle 7 min the first time and 4 to 5 min after, the fifteen tests about 4 min a browser, the three
browsers side by side (Chromium 159, Firefox 162.0, WebKitGTK 2.52.6), of which one token's life is more than 2 min; the two
editors' day, added since, 1 min 40 s in Chromium.

`.github/workflows/browser.yml` runs those of Chromium each night on main and by hand (Actions > Browser > Run
workflow): the bundle, which the `webui` job's check does not make, then every `chromium::` test with the
runner's Chrome, one missing being a failure; the screenshots are kept when a test fails. Written on
2026-12-30 where it could not be tried. Firefox and WebKitGTK are run by hand before a release.

Run on 2026-12-30 on the code of 0.16.0 (Linux, 4 cores, Chromium 159, Firefox 162.0.2 from conda-forge, WebKitGTK
2.52.6): every test of the embedded report, nine with the new one, in the three browsers, about 4 min 30 s a browser with the
three side by side; the ten others of `browser_control` in Chromium, 8 min with other builds beside them.

## Kubernetes

`.github/workflows/kubernetes.yml` runs `cargo xtask deploy kind-smoke` and `cargo xtask deploy
controller-smoke` ([kubernetes.md](kubernetes.md#validation)), one job each, on a Linux runner: once
a day, on demand, and on a push to a `ci/kube*` branch. Each job builds the image from the sources
and deletes its cluster; nothing is published. The gate keeps only the static checks
(`cargo xtask deploy check`).

## GitHub jobs

`.github/workflows/ci.yml`, on pushes to main and on pull requests:

| Job | Runs |
|---|---|
| lint | `cargo xtask ci lint`, then a check that `Cargo.lock` did not change |
| test (ubuntu-latest, windows-latest, macos-latest) | [five parts](#the-tests-in-parts) each (`tests.yml`, nextest, a JUnit report for each part), then the check of that name |
| webui | `cargo xtask ci webui` with the wasm32 target |
| MSRV (ubuntu-latest) | the same five parts on the `rust-version` of the root `Cargo.toml` (1.95), and a check of the examples |
| deny | `cargo deny --all-features --locked check` over `deny.toml` (prebuilt cargo-deny from `taiki-e/install-action`, no Rust build) |

`.github/workflows/plan-check.yml`, on the same events, runs `cargo xtask plan-check` in a job of
its own (below), so a planning-docs failure shows as its own check, apart from the code jobs.

- **Toolchain.** The lint, test and webui jobs use the toolchain pinned in `RUST_TOOLCHAIN`. A
  new Rust release therefore does not empty the caches; bump it deliberately (the nightly
  latest-stable job shows what a bump brings).
- **Caches** (`Swatinem/rust-cache`, compiled dependencies). One entry per job and OS, keyed on
  the toolchain, `Cargo.lock`, the member manifests, the `CARGO_*` environment and a hash of the
  root `Cargo.toml`'s `[profile.*]` sections, those of BIcraft's own crates left out (the cache
  holds none of them). The tests have three entries a system: the engine's three parts share one, `apps` and `rest` have theirs. Only pushes to main save; pull requests restore
  main's entries and never write, so the cache budget keeps main's. `CACHE_VERSION` starts
  every entry afresh.
- **Concurrency.** A new push to a pull request cancels its running checks; runs on main always
  finish, since they save the caches.
- **Pinned actions.** Every `uses:` names a commit SHA, with its tag in a comment
  (`actions/checkout@<sha> # v7.0.1`); a moved tag cannot change what runs. Dependabot
  (`.github/dependabot.yml`) proposes the new SHA and tag weekly, all actions in one pull request.

`.github/workflows/release.yml`, on a `v*` tag, builds the release assets with `cargo xtask dist`
([releasing.md](releasing.md#github-release-workflow)). Its Linux job (`ubuntu-22.04`) uploads the
AppImage, `bicraft-<version>-x86_64.AppImage`, next to the Linux archive: `dist` downloads the pinned
AppImage runtime and libraries with `curl` and smoke-tests the AppImage with
`--appimage-extract-and-run`, since the runners have no FUSE, then opens its window under Xvfb. The release job lists it in `SHA256SUMS` and attaches it to the draft
release with the other assets.

## Planning documents

```text
cargo xtask plan-check [--check | --write] [--base REF]
```

Not part of the gate, which stays on the code: the lead runs it at each merge before committing,
and the `plan-check` workflow runs it on pull requests and pushes. It checks that:

- each row of the open table of `docs/gaps.md` links to its own entry heading in
  `docs/gaps-open.md` (or to a note), no gap id appears twice, each entry of `gaps-open.md` has a
  row unless its heading says `— done` or `— fixed`, no gap has two entries in
  `docs/history/gaps-done.md`, and no open gap has one there, unless a heading says `reopened`;
- every relative link and `#anchor` of the tracked Markdown resolves to a tracked file or folder
  and to a heading of the target (GitHub's slugs: lower case, punctuation dropped, spaces to
  `-`, `-1`, `-2` for duplicates) or an HTML `id`; each broken one is listed as `file:line`. A link to a
  folder that `.gitattributes` leaves out of the public tree (`oracles/`) counts as broken, since it is there;
- the "Open gaps" row of ROADMAP.md's headline, between `<!-- OPEN-GAPS -->` markers, holds the
  table's count by priority (`--write` rewrites it; the default only checks), and the ranked
  table of `gaps.md` has as many rows as its "top N" heading and as many "yes" rows as its text says;
- when `docs/gaps.md` differs from the merge base with `main` (or with `--base REF`),
  `docs/history/roadmap-log.md` has a new top line dated today (UTC) or later, or no earlier
  than the last commit's day when the check reruns on an older commit.

## The documented commands

```text
cargo xtask doc-commands [--bin PATH] [--only TEXT] [--list]
```

Not part of the gate: about half a minute with a debug `bicraft-cli` already built (measured
2026-12-23, 4 cores, Linux). It needs `git`, no network and no server, and reads the README, `docs/` (without the gaps
and the history) and `skills/`:

- each `bicraft-cli` line of a fenced block, and each JSON block that calls a command
  (`{"command", "params"}` or `{"commands": […]}`), is **run** on small synthetic files in a temporary
  folder (`xtask/src/doc_commands/fixture.rs`: `Sales.pbip`, `old.pbix`, `model.bim`, a git
  repository…), the examples of one document one after another. An output shown under
  `$ bicraft-cli …` is compared by its member names, or by the first word of its lines;
- a form (`[--open]`, `PATH`, `…`), a command in the text and `command {parameters}` are **checked**:
  the subcommand, each option and each parameter must be one the program accepts;
- the same for `bicraft-cli help` and for each command's own documentation (`bicraft-cli describe`),
  which must also name every parameter accepted;
- every command must be explained in some document, the generated pages (`docs/agents/commands-ui.md`, `docs/agents/commands.md`) aside;
- every option of `bicraft-cli serve` must have its row in `docs/server/settings.md`.

The pages of the [user guide](../guide/README.md) work on their own files, `docs/guide/data/`, copied beside the
fixture's. A name a page has in bold is a button, a tab, a pane or a field: each must be a phrase of the
interface (`crates/ui/lang/template.json`), so a page fails when its button is renamed. Names of the data go in code
spans.

What a document may say, unseen by its readers:

- an example that needs more than files says so in the fence's info string, which GitHub does not
  show: ` ```sh needs-server `, `needs-database` or `needs-app`. Its commands and options are
  still checked, it is not run, and the last line counts them;
- `<!-- output of: bicraft-cli … -->` on the line before a block says which command prints it.

A new example should use the files of the fixture, or add its own there. `KNOWN`
(`xtask/src/doc_commands/mod.rs`) holds the defects of the program it found, each in a gap; an entry
fails once it no longer applies.

## Assets and dependencies

- **`cargo xtask assets`** (in `lint`): every file under `assets/`, `docs/images/` (the README's
  images) and `crates/render/geo/`, every font under `crates/ui/fonts/` and
  `crates/render/fonts/`, and the UI's icons (`crates/ui/src/icons.rs`, drawn in code) have a
  table row in `ATTRIBUTION.md` naming them in backticks: the path, a folder
  (`crates/render/fonts/`), a glob (`dir/*.png`, `dir/**`), or a bare file name in a row that
  names its folder. A folder or glob wider than the checked folder (`docs/` cited as a source)
  covers nothing in it. It fails listing the files without a row, and the rows naming a
  checked file that is gone. It also fails on a tracked script or page source (`ps1`, `mjs`,
  `js`, `py`, `sh`, `c`, `h`, `cs`, `ts`, `html`, `css`) outside the places that hold them
  (`SCRIPT_PLACES` in `xtask/src/assets.rs`): the visuals, the viewer's pages, the installers and
  the maintainers' `oracles/`, which the public repository leaves out.
- **`cargo xtask deny`** runs `cargo deny --all-features check` when cargo-deny is installed
  (`cargo install cargo-deny --version 0.20.2 --locked`), else prints a note and succeeds; the
  `deny` job runs it on every push. `deny.toml`: permissive licences only, each used today;
  per-crate exceptions with their reasons (`colored`, MPL-2.0, a test-only dependency of
  `egui_kittest`; the OFL and Ubuntu font licences of the embedded fonts); crates.io the only
  source; RustSec vulnerabilities fail, unmaintained crates fail for direct dependencies; no
  advisory is ignored (an ignore must say why it does not reach BIcraft, and goes with the
  upgrade: zip 9, skrifa and harfrust removed the last six, docs/gaps.md G38); duplicate major
  versions warn.
  An advisory published after a commit fails the job on the next run, with no change in the
  tree.
- **`cargo xtask sbom [--out FILE]`** (not in the gate) writes a CycloneDX 1.5 JSON software bill
  of materials of the shipped binaries, `bicraft` and `bicraft-cli`. Its components are the crates
  of both binaries' dependency graphs for the four release targets (one `cargo metadata --locked`
  run with a `--filter-platform` per target of release.yml's build matrix), over normal and build
  edges and never dev edges, the walk that gives the archives' `THIRD_PARTY_CRATES.md`
  ([releasing.md](releasing.md)). Each crates.io crate has its name, version, purl
  (`pkg:cargo/NAME@VERSION`), its manifest's licence expression and the SHA-256 checksum
  `Cargo.lock` records; the workspace crates are components too (applications for the two
  binaries, libraries for the rest), without purl or hash since they are built from this tree;
  `dependencies` lists every edge. A crate from another source than crates.io, or one
  `Cargo.lock` has no checksum for, is an error. Two runs give the same bytes on any host:
  components and edges are sorted, there is no serial number, and `metadata.timestamp` is written
  only when `SOURCE_DATE_EPOCH` is set. Without `--out` it prints to stdout. The release job of
  release.yml does not call it yet: a step beside `SHA256SUMS` would run `cargo xtask sbom --out
  bicraft-<version>.cdx.json` and attach the file to the draft release (a workflow change, its
  own pull request).
- **Dependabot**: weekly, Mondays; crates grouped (the egui stack together, other minor and
  patch bumps together, each major alone; three open pull requests at most), actions in one
  group (two at most).

## Timings

Measured on 2026-11-04 on the maintainer's laptop (shared with other builds, `CARGO_BUILD_JOBS=2`,
cold target directory), before and after this setup. GitHub timings follow the first runs on
main.

Cold `cargo xtask ci`, per step (minutes:seconds). "After" on Linux reused the dependencies of
an earlier run (as a GitHub job restoring its cache does); every workspace crate was rebuilt.

| Step | Windows before | Windows after | Linux (WSL) before | Linux (WSL) after |
|---|---|---|---|---|
| fmt | 0:11 | 0:11 | 0:39 | 0:24 |
| clippy | 4:06 | 6:29 (machine busier: clippy does not depend on the profiles) | 4:42 | 1:30 (check artifacts reused) |
| test build | 13:42 | 28:43 (dependencies cold, at opt-level 2) | 9:40 | 11:55 |
| test run | 30:13 (`cargo test`) | 2:08 (nextest) | 26:32 (`cargo test`) | 1:38 (nextest) |
| doctests | in the test run | 0:16 | in the test run | 0:22 |
| layers, docs, profiles | 1:38 (built xtask) | 0:02 | 1:31 (built xtask) | 0:06 |
| webui | 1:57 | 3:36 | skipped (no wasm32 target) | skipped |
| **total** | **~52 min** | **41:24** | **~43 min** | **15:55** |

- **Test run.** The CPU time of all tests fell from 14,200 s to 873 s on Linux (8,300 s plus
  five 20-minute timeouts to 1,313 s on Windows): 2,300 tests, all passing under nextest on both
  systems. The five engine differential tests named above take 80 to 115 s each and set the
  wall time of the run; every other test takes under 25 s.
- **Test build, dependencies warm** (what a GitHub run with a restored cache compiles), Windows:
  18:03 at `CARGO_BUILD_JOBS=2`, then `cargo xtask ci lint` 3:07.
- **Previous slowest tests** (Linux, `opt-level = 0`): the five engine differential tests over
  20 minutes each; `an_order_by_cut_by_max_rows_is_selected_under_a_cap_with_the_same_answer`
  193 s, `storage_fuzz_matches_the_reference_evaluator` 112 s, the scan kernel's
  `grouped_scans_by_ranges_give_each_group_its_whole_state` 100 s, the engine's big-dimension
  variants 24 to 85 s; now 12 s, 10 s, 18 s and 4 s or less.

### Where the build and test time goes (2026-12-23)

Measured on a 4-core, 16 GB Linux machine of the cloud sessions (Rust 1.97, `CARGO_INCREMENTAL=0`, no
debug info, nothing else running), faster than GitHub's runners. The times of one crate in a build
include the wait for the cores it shares.

| | Before | After |
|---|---|---|
| `bicraft-ui` test binary, compiled | 90, 94 s | 33, 36 s |
| `bicraft-ui` library, compiled | 64, 75 s | 25, 28 s |
| `bicraft-tsbuild` library, test binary | 33 s, 29 s | 4 s, 4 s |
| `xtask` test binary | 32 s | 16 s |
| `bicraft-data` library, alone (three builds) | 55 s | 52 s |
| 1,049 tests of `bicraft-ui` | 138 s | 159 s |
| 2,349 tests of `bicraft-engine` and `bicraft-scan`, time of all tests added up | 1,444 s | 677 s |

- **Optimisation level.** `bicraft-ui`, the CLI, the apps, `xtask` and `bicraft-tsbuild` moved to
  `opt-level = 0`. The UI's tests take 20 s more and its two builds about 100 s less.
- **Waiting, not computing.** The fake database servers sent a reply in several writes without
  `TCP_NODELAY`: each one waited 40 ms for the client's delayed acknowledgement. The four
  HiveServer2 folding tests took 34 to 48 s each for 0.4 s of processor time; alone, Spark's went from
  35.3 s to 0.3 s. A new fake server sets it on each connection it accepts.
- **Tests on less data.** The table below; each keeps its full size in the
  [nightly path](#the-nightly-path).
- **Tried without gain.** `codegen-units` 6 and 64 for `bicraft-data` (60 and 53 s against 52).
- **What is left** is the size of the crates ([below](#what-the-build-spends-2026-12-23)).

| Test (in the gate's run, other tests beside it) | Before | After |
|---|---|---|
| `an_export_sorted_by_a_value_past_the_grouping_caps_writes_its_first_rows` | 146 s | 30 s |
| `topn_over_a_grouping_under_small_caps_gives_the_same_rows` | 69 s | 7 s |
| `topn_over_a_grouping_by_ranges_gives_the_same_rows` | 68 s | 9 s |
| `storage_engine_matches_the_reference_evaluator` | 66 s | 6 s (alone) |
| `storage_engine_matches_the_reference_on_dirty_data` | 65 s | 6 s (alone) |
| `storage_engine_matches_the_reference_on_sorted_runs` | 65 s | 6 s (alone) |
| `every_command_survives_empty_and_hostile_params` (four threads) | 70 s | [below](#shorter-tests-2026-12-23) |

### What the build spends (2026-12-23)

Measured on the same kind of machine (4 virtual cores, 16 GB, Linux) with the pinned Rust 1.99.1,
`CARGO_INCREMENTAL=0` and no debug info: `cargo build --tests -p bicraft-engine -p bicraft-data`.

| | Time | Processor time |
|---|---|---|
| Nothing built yet, before | 17:00 (a small build beside it for 8 minutes) | 54:08 |
| no thin local LTO | 13:52 | 45:42 |
| and 8 parts a crate, macros unoptimised, six engine test binaries | 9:48 | 35:31 |
| and dependencies in one part: what is kept | **8:58** | **32:54** |
| Dependencies built, every BIcraft crate below the engine changed, before | 10:22 | 38:54 |
| the same, after | **6:29** | **24:31** |

The library of the engine alone (its `rustc` run again with other settings, nothing else running):

| | Time | Processor time |
|---|---|---|
| before (16 parts, thin local LTO) | 186 s | 454 s |
| no thin local LTO | 172 s | 375 s |
| and 8 parts | 120 to 134 s | 284 to 313 s |

- **Where a compilation goes** (`-Ztime-passes`, before). Reading, types and borrows take 50 s of the engine's
  library on one thread, the metadata and the inlining it holds 20 s, listing the functions to generate 16 s.
  LLVM takes the rest: 40 s of optimisation on four threads, then nearly a minute of thin local LTO, which
  optimises each part again with the others in sight.
- **The tests pay a little of it back.** Without local LTO, the 1,333 tests inside the engine took 797 s of
  processor time instead of 729, the 608 of `bicraft-data` 76 instead of 78. Dependencies built in one part,
  where the compiler sees the whole crate at once, make up for part of it. Eight parts a crate and one for a
  dependency also generate fewer copies of the same function, hence the shorter build.
- **What the generated code is made of** (`cargo llvm-lines`): 5.7 million lines of LLVM IR for the engine's
  library, in 159,000 functions. No function is over 7,515 lines (`theme::fluent2::doc`, 0.1 %); 40 % are the
  crate's own, 48 % the iterators, options and vectors of the standard library made for its types: `Vec` from
  an iterator 3.3 % in 2,165 copies, `drop` 2.4 % in 15,041, the stable sorts about 4 % in 143. Nothing left
  there is worth a change of its own.
- **Dependencies' features** were read one by one (`cargo tree -e features`): none unused that costs a build.
- **Procedural macros** were built at `opt-level = 2` as any dependency (`[profile.dev.package."*"]` wins over
  `build-override`): 358 s of the units' times in one build. The seventeen longest, `syn` included, are at 0.
- **One link less each.** An engine test binary holds the whole engine, 130 MB, and links in 2 to 4 s on Linux
  with `lld` (longer with Windows' linker, not measured). There were twelve, six remain, and `cargo xtask ci`
  no longer builds the nine examples of the workspace (`--lib --bins --tests`): clippy checks that they
  compile.

### Shorter tests (2026-12-23)

Same machine, one nextest run of the two crates before and one after, the tests beside each other unless said.
Every earlier test is still there, and what the gate no longer runs of three of them the nightly run does.

| Test | Before | After |
|---|---|---|
| all tests of `bicraft-engine` and `bicraft-data` (3,169, then 3,174) | 454 s | **273 s** |
| the same, processor time | 25:26 | **13:56** |
| `every_command_survives_empty_and_hostile_params` | 71 s | 28 s |
| the same, alone, four threads | 43 to 56 s | **17 to 19 s** |
| `every_fast_path_answers_as_the_general_evaluator` | 149 s | 10 s |
| `an_export_sorted_by_a_value_past_the_grouping_caps_writes_its_first_rows` (3,000 rows instead of 6,000) | 43 s | 18 s |
| `no_template_example_or_recipe_is_flagged` | 41 s | 12 s |
| `composite_cells_agree_with_the_cells_one_by_one` (160 queries instead of 260) | 33 s | 4 s |
| `*_measures_of_two_facts_*`, two connectors | 24 s each | 6 s |
| `*_measures_made_of_several_aggregates_*`, five connectors | 12 to 13 s each | 4 s |
| the four tests that build every visual of BIcraft | 5 to 12 s each | 1 to 3 s |

- **The hostile parameters.** The same 367 commands, the same values, the same check after each command. Its
  cost was in what the successful runs do. The sample's pages are 240 × 180 instead of 1280 × 720 (a PDF, a
  print and a picture cost by the pixel); only the commands that may touch files get a copy of the sample's
  folder, and the test checks that the shared one is left as it was; `template.new` stops at its first success
  but in the empty session, since every session then holds the same new document; the parameters are written
  out for a failure only. The rest is the engine's:
  - the steps of an atomic batch no longer compare and copy the model and the report one by one
    (`history.rs`): `template.new` takes 580 million instructions instead of 921;
  - a visual's catalogue of phrases is found in one reading of its sources (`visual_runtime.rs`): 93 % of the
    4,371 million instructions of one export;
  - `objects.import`, `model.unused` and `model.remove_unused` read their lists before the files and the
    analysis; a command is found by its name in a table; an entered table is compressed at level 6 instead of
    9 (a third of the time, 3 % larger).
- **One snapshot for all.** `compare_paths` (the DirectQuery tests) took a snapshot of the whole page for each
  visual it compared, 42 visuals in one test: one snapshot holds them all.
- **The longest first.** Nextest starts the tests that take 20 to 40 s before the others (`priority` in
  `.config/nextest.toml`): the report templates' came last, in the order of the names, one core busy and the
  others idle.
- **One model of twenty.** In `every_fast_path_answers_as_the_general_evaluator`, the queries over one random
  model, the seventh, took 85 of the 128 s the test took alone. The gate starts at the model after it, still
  240 queries; the nightly run has the first seven.

### Tests under load, and shorter (2026-12-24)

Gap G600. The same machine (4 cores, 16 GB, Linux), Rust 1.97; each binary run by itself with four test threads,
nothing else running, once before and once after.

| Test | Before | After |
|---|---|---|
| the 1,251 tests of `bicraft-ui` in the gate, times added up | 647 s | **505 s** |
| the same, wall time | 162 s | 127 s |
| `every_surface_is_readable_and_reached_in_a_large_window` | 37 s | 19 s |
| `every_surface_is_readable_and_reached_in_the_smallest_window` | 36 s | 18 s |
| `every_dialog_works_from_the_keyboard` | 33 s | 29 s |
| `every_dialog_ends_in_the_footer` | 29 s | 28 s |
| the 85 tests of `http_viewer.rs`, wall time | 52 s | 43 s |
| `both_ways_role_over_a_pbix` | 27 s (26.4 alone) | 17 s (11.8 alone) |
| the seven other `*_role_over_*` | 17 to 19 s | 16 to 17 s |
| `odata_nested_expand_reads_every_level_inline` with the 31 others of `http_server.rs` (four test threads) | 16 s | 2.2 s |
| `a_visual_filtered_beside_time_intelligence_counts_the_rows_dax_gives` (alone) | 20.9 s | 17.5 s |
| `a_record_that_dribbles_in_ends_at_the_deadline` | 10 s | about 2 s, the deadline it sets |

- **Every frame of every UI test is read** for controls without a name or a reason (`tests/named.rs`,
  `tests/greyed.rs`): they now look inside the open dialogs only, and list a frame's nodes only when something
  has to be looked up. The surfaces are looked at in several languages at a time.
- **Two worlds at a time.** The tests of what a reader under a role may see ask two servers the same questions,
  side by side now; and the engine no longer folds a subtotal from a grouping with far more places than
  the table has rows.
- **Not shorter.** The calendars, the random comparisons and the exports past the caps spend their time in the reference
  evaluator, which is what they compare with.

### The release binaries (2026-12-23)

The release profiles are unchanged. `bicraft-cli` built before and after the changes to the engine, run in turn
on the same machine:

| | Runs of each | Before | After |
|---|---|---|---|
| edit loop ×100, one `bicraft-cli run` batch (300 commands) | 3 × 3 | 5.9 s | 5.6 s |
| 100 tool calls on the 10-page project, over MCP | 60 | 94 ms | 95 ms |
| one edit of that project in its own process (`measure.add`, `file.save`, `report.validate`) | 120 | 155 ms | 154 ms |
| `measure.add` and save, a PBIX with 8 MB of storage | 50 | 291 ms | 292 ms |
| 200 `measure.add` in one batch, a model of 1,000 measures | 12 | 166 ms | **85 ms** |
| `visual.export_bicraft_visual`, one visual, then the seventeen (same bytes) | 7 | 172 ms, 2.8 s | **85 ms, 1.3 s** |
| `template.new`, the retail template | 7 | 324 ms | 312 ms |

The first two are cases of [the benches](benches.md). The sixteen command-line cases of `cargo xtask bench`
ran three times each: the small differences they showed were gone over 50 to 200 runs in turn.

### The next Rust (2026-12-24)

The gate's steps ran one by one with the pinned Rust 1.99.1 and with 1.100.1, the latest stable (4 cores, 16 GB, Linux,
`CARGO_INCREMENTAL=0`, no debug info, the two builds side by side with two jobs each).

| | 1.99.1 | 1.100.1 |
|---|---|---|
| format, clippy (`--workspace --all-targets --all-features`) | pass | pass, after one line |
| the same clippy for `x86_64-pc-windows-msvc` and `aarch64-apple-darwin`, the browser app's check for wasm32 | pass | pass |
| the workspace's tests, built from nothing | 31:41 (60:24 of processor time) | 32:14 (61:33) |
| the gate's 8,688 tests | 15:43, one failed (a golden file, since corrected) | 16:37, all pass |
| doctests, fuzz targets | pass | pass |

- **New in 1.100.1.** clippy reads `#[cfg(test)] if … { return false } true` as a needless `bool`
  (`preview_columns.rs`), and cargo names the dependencies a crate does not use, for each target: `thiserror` in
  `bicraft-view`, `bicraft-env` in `bicraft-auth` on Windows. Two it does not name were found by reading the sources,
  in `bicraft-salesforce` and `bicraft-rdl`.
- **From Linux, the targets of the other systems** need no compiler of theirs: `CC_<target>`, `CXX_<target>` and `AR_<target>` name a script that
  writes empty files, as for [macOS](#macos), Windows included.
- **`Cargo.lock`.** `ahash` 0.8.17 removes four crates (`getrandom` 0.3, `r-efi` 5, `wasip2`, `wit-bindgen`). It is the
  only update that removes a second version of a crate that is built and brings no other: a whole `cargo update` adds more than it removes.
- **Where the longest crates' time goes** (`rustc -Zself-profile`, each library alone, profile dev, times of all threads added up):

| | `bicraft-engine` | `bicraft-data` | `bicraft-render` |
|---|---|---|---|
| LLVM: optimisation, then machine code | 167 s + 149 s | 56 s + 44 s | 47 s + 38 s |
| types and borrows | 31 s | 8 s | 5 s |
| the function that takes longest there | 0.4 s (`commands::COMMANDS`) | 0.1 s | 0.1 s |

  Nothing in our code is slow to compile by itself: the time follows the amount of code, spread evenly over the eight parts of
  each crate. No change came of it.

### Fewer test binaries (2026-12-24)

Gap G666. A file of `tests/` is a binary of its own unless `Cargo.toml` says otherwise, and each links the crate and all
below it: 157 MB for each of the sixteen of `bicraft-mcp`. `bicraft-mcp`, `bicraft-cli` and `bicraft-webdata` had
forty-two, ten remain: the files are modules of `tests/it/main.rs`, and a test's name starts with its file's
(`http_tls::…`; run one file with `cargo test -p bicraft-mcp --test it http_tls`).

- A file that changes something of the whole process stays a binary of its own, since `cargo test` runs a binary's
  tests in one process: `http_weeks` and `http_policy_years` move the clock, `http_attack` and `http_docviews` set the memory
  limit. So do `fuzz_smoke`, a name the nightly run looks for, and `browser_control`, which the guides name.
- A test that runs itself again in a child process names itself with `module_path!()`: a name written out matches
  nothing once its file is a module, and a run of no test passes. `http_reach.rs` also checks that one test passed.
- Helpers of `testsupport/` are mounted once, in `main.rs`; clippy refuses a file mounted twice in one binary.
- `every_test_file_is_in_a_binary` (`testsupport/binaries.rs`) fails for a file no binary holds.

### The engine's tests, a package of their own (2026-12-24)

Gap G666. A profile gives one optimisation level to a whole package. The engine needs one, its tests' own code does
not, and `rustc` spent three times as long on it: hence `bicraft-engine-tests`, at `opt-level = 0`
([Where engine tests go](#where-engine-tests-go)).

The integration tests of the four crates compiled again after a touch, everything below them built (4 cores, 16 GB,
Linux, Rust 1.97, no debug info), old tree and new in turn, three times:

| | Before | After |
|---|---|---|
| the engine's six binaries, and the 42, then 10, of the server, the command line and the web connectors: wall time | 61, 53, 51 s | **25, 20, 24 s** |
| the same, processor time | 210, 182, 179 s | **74, 67, 76 s** |
| `model` alone, its `rustc` run again: processor time | 46 s | **15 s** |
| `report` alone | 73 s | **20 s** |
| the 628 tests of `model`, run in one process: processor time | 102 s | 109 s |

Both trees compile the same libraries. Built from nothing, the seven crates took 543 and 493 s before (35 and 31 min of
processor time) and 548 s after (34): two runs of one tree differ by more than the two minutes of processor time won,
so the gain shows only where the tests are what is compiled.

- **It works above the engine only.** At `opt-level` 0 and 1 a crate uses the copies of generic code (`Vec`, `HashMap`
  and the like) that the crates below it already hold instead of making its own. The twenty-seven connector crates
  build in 67 to 72 s of processor time at 0 instead of 232 to 237, and their own 805 tests take 10 s more, but the engine then
  ran the connectors' unoptimised copies in its own loops: its storage tests went from 6 s to between 17 and 24. So a crate
  below the engine stays at 1.
- **Tried without gain.** The dependencies at 1 instead of 2, so that the crates above use their generic code: 542 s from nothing
  instead of 548, the same 34 min of processor time, and a storage test of 5.4 s takes 7.7.

### Shorter tests, again (2026-12-24)

Gap G666. No test was removed, ignored, moved to the nightly run or given fewer cases.

Each test alone, old tree and new in turn, three times, the median; processor time in brackets. The totals of whole runs
an hour apart say nothing here: the seven crates' tests took 641 s before (one run, one test killed at its limit), 563 and
649 s after, and the engine's unchanged tests, added up, 568, 671 and 745 s, on a machine shared with others; run in turn, they take the same time
in both trees.

| Test | Before | After |
|---|---|---|
| `measures_in_one_context_nest_a_thousand_deep` (once) | killed at 300 s | **2 s** |
| `a_project_every_day_with_years_then_months` | 32 s (32) | **19 s** (18) |
| `three_years_of_refreshes_follow_the_policy` | 29 s (45) | **21 s** (35) |
| `both_ways_role_over_a_pbix`, one of the eight `*_role_over_*` | 9.5 s (12.9) | **5.8 s** (9.2) |
| `a_source_that_never_answers_holds_nothing` | 12.5 s (0.1) | **4.2 s** (0.1) |
| `a_saved_and_reopened_model_answers_as_before` | 34 s (34) | **28 s** (29) |
| `the_first_rows_are_those_of_the_whole_evaluation` (`bicraft-data`) | 11.1 s (19.8) | **8.8 s** (13.0) |
| `the_reading_direction_turns_the_hit_zones` | 11.3 s (11.3) | **8.9 s** (8.9) |
| `plain_tcp_fingerprints_and_host_lists` (`bicraft-exasol`) | 15 s, waiting | about 2 s, the time it sets |
| `readers_read_the_rows_of_their_own_view`, one of the tests that start a server | 0.19 s | **0.09 s** |
| `show_panes_toggles_the_five_panes`, one of the tests that open the app | 0.24 s | 0.22 s |
| `every_command_survives_empty_and_hostile_params`, `every_template_replays_validates_and_saves_in_both_languages`, `edges_of_groupings_give_the_general_answer` | 32, 21, 19 s | the same |

- **Paths, not measures.** `Engine::empty` (`preview_eval_held.rs`), which tells whether a value is blank where its tables
  have no row, followed a measure once for each path to it. Measures that each read the two before them have as many paths as
  the Fibonacci numbers: `measures_in_one_context_nest_a_thousand_deep` was killed after five minutes, one
  core busy to the end of the run.
- **Once for all.** Each interpreter of M made the table of the library's functions again, one interpreter for each thread of
  a step evaluated by blocks; a visual's type was looked up in a copy of the 1.3 MB theme schema, text by text;
  `EARLIER` wrote the label of its error message for every row. Users gain what the tests do.
- **A server stops at once.** Its threads that look at something now and then slept to the end of their wait, 0.1 to
  0.2 s, before the server could be dropped: they are parked, and `Drop` wakes them.
- **In the tests themselves.** The reference of the refresh policies wrote two names to compare two days, and found the period
  of each day of the archive instead of each period; the numbers of an answer were looked for at each of its
  characters; hit zones were read from a page also compressed as a PNG; three sources that never answer are asked side by
  side; a connection that fails by waiting has two seconds instead of fifteen.

### Half the time (2026-12-29)

Gap G1162. The whole suite and its parts on one cloud machine (4 cores, 16 GB, Linux, Rust 1.100.1, `CARGO_INCREMENTAL=0`, no debug info), one run each.

| | Build | Tests | In all |
|---|---|---|---|
| Before: everything on one machine, 10,389 tests | 23:28, from nothing | 26:54 | **50:22** |
| `engine-1` | 5:14 | 5:59 | 11:34 |
| `engine-2` (its build is that of `engine-1`) | 5:14 | 4:57 | 10:14 |
| `engine-tests` | 7:11 | 5:52 | **13:06** |
| `apps`, doctests included | 4:24 | 6:43 | 11:49 |
| `rest` | 6:11 | 2:38 | 8:52 |

The parts were built one after the other over what the first build had left of the dependencies, as a machine that restores its cache does; the build before was
made in two goes, its two copies of the engine having passed the machine's memory. The two builds are thus not alike; the tests' times are.
Together the parts ran the 10,389 tests of before by name, none twice, and the eight new ones; so did one run of everything after.

**Not taken away: the cost that guarded nothing.** Same cases, same seeds, same checks, all tests at once around them:

| Test | Before | After | What it cost |
|---|---|---|---|
| `a_rename_an_expression_and_new_data_in_one_save` | 138 s | 64 s | the file's metadata read again for each column (also in the program: a column added to a stored table) |
| `saved_edits_hold_the_values_of_a_whole_refresh` | 66 s | 30 s | the same |
| `automatic_date_tables_follow_the_dates`, `columns_follow_what_they_read_without_naming_it` | 35, 38 s | 17, 25 s | the same |
| `no_way_out_shows_a_figure_nobody_computed` | 67 s | 11 s | a visual made to run out of time had the minute the gate gives, on every core; it has the five seconds of users |
| the three `merge::pairs` | 26, 28, 25 s | 8, 12, 13 s | 9,192 waits for the disk in the first |
| `fuzz_smoke` `redact_files`, `hostile_names_answer_as_plain_ones` | 23, 12 s | 12, 5 s | the same waits |

The 27 tests touched took 532 s added up before and 271 after, in one run of everything. **On one machine the whole is no shorter for it**: 28:01 of tests
instead of 26:54, one run each, because the 10,362 others took 5,674 s instead of 5,260 (5,280 in the parts). Nothing in them changed but which start first; whether
that order or the machine that hour made the difference was not looked into. What GitHub gains comes from the parts, not from the shorter tests.

- **The longest first.** The tests of more than 35 s start before the others (`.config/nextest.toml`).
- **Not shorter.** `edges_of_groupings_*` (90 to 100 s), `ranks_under_each_member_*`, `topn_over_a_grouping_under_small_caps_*` and the seams spend their time in the
  reference evaluator or in scans under small caps, which is what they compare. `undo_gives_back_*`, `generated_files_survive_*` and the hostile parameters have no
  single cost that stands out. None was given fewer cases, and none cut in two: with every other test of the engine on another machine, none sets the end of a part.
- **Estimated, not measured, for GitHub's machines**: its Windows took 2.1 times as long for the tests as this machine and some 1.5 to 2 for the build. The longest
  part would answer in 25 to 35 minutes there. Windows and macOS gain more than Linux from the disk not waited for, by how much is not known.

**What the maintainer has to try**, since no session can start the public machines:

1. Push the branch as `ci/shorter-tests` to the repository where the workflows run, and start CI on it by hand (Actions > CI > Run workflow, that branch). The first run has no cache: `Swatinem/rust-cache` saves on `main` only.
2. See twenty parts (five for each of the three systems and MSRV), then the four checks `test (ubuntu-latest)`, `test (windows-latest)`, `test (macos-latest)` and `MSRV (ubuntu-latest)`, spelled as in the protection of `main`.
3. Add up the "tests run" of the five parts of a system: 10,397 on Linux; on Windows and macOS, the number of the last whole run and eight more.
4. Cancel one part of a second run: its system's check must be red, not grey. Break a test in a third, on a branch to throw away: red too, the other systems green.
5. On macOS, read the log of "macOS window test" in the part `apps`: six copies, `ok` each, and no build before them.
6. Merge, let `main` run once to save the caches, and look at their size (Actions > Caches): twelve entries for the tests instead of four, and GitHub keeps 10 GB for a repository. If they push
   one another out, take the entry of MSRV away first (`save-if`).
7. Run again: the times of each part with its cache are the ones to write here. A part that stands out by ten minutes is to be cut in `xtask/src/parts.rs` (`slice`), and in the list of `tests.yml`.
   macOS has five machines at a time for a free account: other pull requests wait.

### The engine's critical path

With the tests down to two minutes, the build is the gate's cost, and the engine sets it.
`bicraft-engine` is compiled twice: as the library, and again as its own unit-test binary
(`bicraft_engine lib (test)`), because its in-crate `#[cfg(test)]` tests compile the whole
library a second time under `cfg(test)`. Both start together once the dependencies are built,
and with two build jobs they share the machine; the crates above the engine and the engine's
integration tests wait for the library.

On 2026-11-05 the engine's tests that need only its public API moved to integration test
binaries (below). Measured on Windows, `CARGO_BUILD_JOBS=2`, `CARGO_INCREMENTAL=0` (as the
GitHub jobs build), dependencies warm, after touching `crates/engine/src/lib.rs`, with the
machine shared with other builds:

| `cargo build --tests -p bicraft-engine` | Before | After |
|---|---|---|
| `bicraft_engine lib (test)` | 561 s, 811 tests | 450 s, 476 tests |
| `bicraft_engine` library | 420 s | 336 s |
| integration tests after the library | 15 s (5 binaries) | 110 s (9 binaries; `model` 38 s, `report` 36 s, `files` 16 s, `commands` 6 s) |
| **wall time** (critical path: `lib (test)`) | **561 s** | **450 s, ×1.25** |

The whole gate gains nothing at two build jobs. Same machine and settings, the engine's sources
changed (everything below it warm), each side run twice:

| Windows, `CARGO_BUILD_JOBS=2` | Before | After |
|---|---|---|
| `cargo build --tests --workspace` | 10:33, 9:35 | 10:20, 10:50 |
| compile time of the engine's units, summed | 909 s, 877 s | 984 s, 941 s |
| `cargo xtask ci test` (test build, then 2,572 tests) | 11:36 | 12:23 |
| of which the nextest run (2,572 tests, 25 skipped) | 102 s | 99 s |

In the workspace build the critical path is the library, then what waits for it: the crates
above the engine, `bicraft_ui lib (test)` (80-105 s), `xtask bin (test)` (80-100 s), and now the
engine's integration binaries (about 100 s instead of 15 s), all on the same two jobs.

The second compile cannot go away while tests stay inside the crate: one in-crate test is
enough to build the library again under `cfg(test)`. And what moves out is compiled again in the
integration binaries, at a higher cost than inside `lib (test)` (the generic code each binary
instantiates from serde_json and the engine's types is compiled and linked once per binary): the
19,500 lines moved cost about 100 s there, against 47 to 111 s saved in `lib (test)`. The engine
on its own builds faster, because its two chains (`lib (test)`, and the library then the
integration tests) now end together; the gate does not, because its second chain already had
other work to wait for. One binary instead of four took 92 s instead of 104 s, within the noise
of a shared machine, so the four binaries by area stay. Removing `lib (test)` entirely
(`[lib] test = false`) would need every remaining in-crate test moved or rewritten against a
`#[doc(hidden)] pub` test surface of the engine's internals (the store, the evaluator's
switches, `refs`, `visual_props`); not done, the internals stay private. More build jobs help as
well: the measurements above use two, the GitHub runners have four cores, where the work
waiting for the library runs side by side.

### A few of the engine's tests

`cargo xtask engine-test FILTER...` builds and runs the engine's unit tests whose file or name holds a `FILTER`, without
compiling the others. `--changed`, or no filter, takes those of the engine's files that git says changed since `main`:
the tests in the file, in the file of its name (`save_tests.rs`), and in the files it declares by `#[path]`.
`--list` says which tests and builds nothing.

It is for the time of the work and replaces no check: it ends by saying how many tests passed and how many it left out,
and `cargo xtask ci` runs them all. When all those chosen are ignored or for another system, it says that nothing ran, and
fails. `--changed` names each file of the engine that changed and has no unit test. The tests of `crates/engine/tests` are not among them (`cargo test -p bicraft-engine-tests`).

- It keeps a copy of the workspace in `<target>/engine-test/tree`, with each `#[test]` that is not asked for replaced by
  `#[cfg(any())]`, and so the module of each file of tests that nothing kept takes a helper from. The rest is the same
  and the lines keep their numbers. A helper left out by mistake is an error of the compiler, never a test that passes.
- The copy has its own build folder, `<target>/engine-test/build`: the first run compiles the dependencies again. In a
  folder shared with the workspace, cargo takes one's crates for the other's and can run the tests of an older build.
  Removing `<target>/engine-test` frees the space.
- The engine is compiled at `opt-level = 0`, not 1 as in the gate, so a test that watches the time can differ, and in 64
  parts instead of 8, which holds less memory at once.
- Two runs with one target folder take turns, from the copy to the end of the tests.
- `--memory 6G` (Linux, with systemd) stops the build and the tests at that size, so that they do not take the memory
  of the rest of the machine.

Measured on 2026-12-31 on a Linux laptop (12 threads, 15 GB, other programs open), `CARGO_BUILD_JOBS=2`, the dependencies
built, one run each; the memory is the most that the processes of the build and the tests held:

| | Tests run | Time | Memory |
|---|---|---|---|
| `save` (21 files) | 41 | 89 s | 5.0 GB |
| `kept_here` | 10 | 83 s | 4.9 GB |
| `preview_eval_rels` | 14 | 79 s | 5.0 GB |

The whole unit-test binary did not build there within 6.2 GB. More build jobs hold more at once. The build is not
incremental: one took 52 s after another, but most went past 6.5 GB, reading back what the last one had kept.

### Where engine tests go

`crates/engine/tests/` holds the engine's integration tests. A new engine test goes there when
it drives the engine only through its public API (`Session::execute`, the public fields of
`Session`, `COMMANDS`, the re-exported types), in the binary of its area:

| Binary | Area |
|---|---|
| `tests/model/` | model edits, history, import, model readers and properties, partitions, perspectives, translations, Power Query, data sources, storage statistics, DAX queries; the calendar's golden answers and timings (`calendar_golden.rs`, `calendar_bench.rs`) |
| `tests/report/` | report commands, checks and repairs, bound values, usage, themes, interactions, filters, the snapshot |
| `tests/files/` | saving, converting, diffing, new packages, the PBIP data cache, opening in Desktop, auto-recovery; the pinned corpus, the layout oracle and real reports (`corpus.rs`, `layout_oracle.rs`, `real_reports.rs`) |
| `tests/commands/` | the command table, its UI placement, the server-mode roles; the process's clock (`local_clock.rs`) |
| `tests/hostile_params.rs`, `tests/fuzz_smoke.rs` | a process of its own (a panic hook), a name the nightly run looks for |

The package `bicraft-engine-tests` holds these files (`crates/engine-tests/Cargo.toml` names the seven binaries;
the files stay in `crates/engine/tests/`): `cargo test -p bicraft-engine` runs the tests inside the crate only,
`cargo test -p bicraft-engine-tests` these. The six small files beside
the folders are modules of a binary (`#[path = "../corpus.rs"] mod corpus;`), run as
`cargo test -p bicraft-engine-tests --test files corpus`. A new file of `tests/` that no binary holds
fails `every_test_file_is_in_a_binary`.

Each binary's `main.rs` mounts the files under the module path they had inside the crate
(`#[path = "."] mod snapshot { #[path = "snapshot_tests.rs"] mod tests; }`; the `#[path = "."]`
keeps the files next to `main.rs`, as a path through a missing directory does not resolve on
Linux), so a test keeps its name when it moves, and the nextest filters (`.config/nextest.toml`,
`xtask/src/heavy.rs`) match by name within `package(bicraft-engine-tests)` whatever the binary. A test names the
engine's folder `crate::ENGINE`, not `CARGO_MANIFEST_DIR`, which is the package's. Add a
file to an existing binary rather than a new binary: each binary links the library again.
Helpers stay in each file; `testsupport/tempdir.rs` is shared through `#[path]`.

A test stays inside the crate (`src/*_tests.rs` or a `mod tests` block) only when it needs a
private item: the store and the evaluator internals (`preview_eval_*_tests.rs`,
`preview_tests.rs`, `memory_*_tests.rs`, `concurrency_tests.rs`), a `#[cfg(test)]` hook of the
library (the fake Databricks endpoint of `refresh_tests.rs`, the evaluator's switches), or a
private function (`visual_props::apply_props`, `refs`, the `citest`, `sources`, `sandbox` and
`pbix_struct` internals). Where only some tests of a file need one, the file is split: the
in-crate part keeps the same file name and module path and says which items it needs
(`src/save_tests.rs` and `tests/files/save_tests.rs`, for instance).
