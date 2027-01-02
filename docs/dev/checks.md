# The checks

How a change is checked before it is merged: the gate on your machine, GitHub's jobs, the tests and where a new one goes, the nightly run, fuzzing, and the speed of the window. How the engine's
answers are tested is in [engine.md](engine.md), how the drawing is in [render.md](render.md).

## The gate

`cargo xtask ci` is the gate. A change is done when it passes on Windows and on Linux.

```text
cargo xtask ci [lint] [test] [webui] [--part NAME] [--only FILTER] [--since BRANCH] [--no-nextest]
```

Without a group the three run. The run stops at the first failure and prints how long each step took. The steps are the list `STEPS` of `xtask/src/ci.rs`.

### What it runs, in order

| Group | Step | Fails on |
|---|---|---|
| `lint` | `fmt` | code that `cargo fmt` would change |
| | `conflicts` | a git conflict marker in any tracked text file (`plan/` apart) |
| | `layers` | a dependency that does not point to a lower layer (`TABLE` in `xtask/src/layers.rs`; a new crate is registered there) |
| | `docs` | the vendor's performance figures in Markdown, a page for people over 300 lines, a page of the code over 700, a page of `docs/` that no index leads to, a gap number in a heading or the wordings of a log ("done" or "since" with a date, an agent's branch), a comment that names a page or a section that is not there, a parity count, command page or licence copy out of date |
| | `module-docs` | a module without its `//!` line and its `//! Role:` line, or a role word that `xtask/vocabulary.toml` does not have |
| | `temp-dirs` | a direct call of `temp_dir`: a test takes its folder from `testsupport/tempdir.rs`, shipped code from `bicraft_env::scratch` |
| | `messages` | an error's text with a run of spaces, a value written `{x:?}` or a path of the source, or a translated message the engine no longer writes |
| | `assets` | an asset without its row in `ATTRIBUTION.md`, or a script outside its places ([below](#assets-and-dependencies)) |
| | `lang` | a catalogue of `crates/ui/lang/` that no longer matches the code ([translating.md](translating.md)); a missing translation never fails |
| | `profiles` | a profile of the tests that turns off overflow checks or debug assertions; a library without an example in its doc comments that does not say `doctest = false`, or one with an example that does |
| | `clippy` | any warning, on every target and feature of the workspace |
| | `fuzz` | a cargo-fuzz target that no longer compiles, or `fuzz/Cargo.lock` out of date |
| `test` | `test` | a test, the heavy ones left out |
| | `doctests` | an example in a doc comment |
| `webui` | `webui` | the browser app not compiling for `wasm32-unknown-unknown` (skipped with a note without that target) |

- Exceptions are lists in the code, each entry with its reason: `EXCEPTIONS` in `xtask/src/temp_dirs.rs`, `LONGER` and `LONG_CODE` in `xtask/src/page_length.rs` (the second only shrinks), `SCRIPT_PLACES` in `xtask/src/assets.rs`,
  `xtask/map-undocumented.txt`. An entry that is no longer needed fails too, except in `SCRIPT_PLACES`. A new module never goes on the last list.
- `fuzz/` is a workspace of its own that clippy does not reach. After a change of version, run `cargo update -w --manifest-path fuzz/Cargo.toml`.

### Which part for which change

| You changed | Run while you work |
|---|---|
| one crate | `cargo test -p <crate> [<test>]`, then `cargo xtask ci test --only 'package(<crate>)'` |
| the engine | `cargo test -p bicraft-engine` (tests inside the crate) and `cargo test -p bicraft-engine-tests` (its public side) |
| a phrase of the interface | `cargo xtask lang`, then `cargo xtask ci lint` |
| a command or its button | `cargo xtask commands-ui`, which writes the command pages |
| Markdown | `cargo xtask docs` and `cargo xtask plan-check`; `cargo xtask doc-commands` when an example changed |
| a dependency | `cargo xtask deny` |
| `deploy/` | `cargo xtask deploy check` |
| a parser | its `fuzz_smoke` test, with more inputs ([below](#the-smoke-tests)) |
| the look or the speed of the window | the tests of `bicraft-ui`, screenshots, `cargo xtask ui-speed` |

Then the whole gate. `--only` takes a filter of cargo-nextest and runs no doctest.

### On a small machine

The whole gate asks for many cores, memory and disk. On a machine of a few cores, build and test the crates you changed, push the branch, and say which checks did not run. Never report a check that
did not run as passed. `CARGO_BUILD_JOBS=2` keeps the memory down: the engine is compiled twice, as a library and with its own tests, and both at once need several gigabytes. Set `CARGO_TARGET_DIR`
outside the repository.

### What changed first

On a computer the tests of the crates you changed run first, then those of the crates above them, then the others. It is an order: no test is left out (`xtask/src/first.rs`).

- What changed is what differs from the nearest of `origin/main`, `main`, `origin/next` and `next`, uncommitted files included. `--since BRANCH` names another base.
- A file of no crate (`Cargo.lock`, `testsupport/`) moves nothing forward. Without git, without these branches or with `cargo test` there is no such order.

## GitHub's jobs

`.github/workflows/ci.yml` runs the same commands side by side:

| Job | Runs |
|---|---|
| lint | `cargo xtask ci lint`, then a check that `Cargo.lock` did not change |
| test (ubuntu-latest, windows-latest, macos-latest) | the tests in five parts, then one check that is green only when every part passed |
| webui | `cargo xtask ci webui` |
| MSRV (ubuntu-latest) | the same five parts on the oldest Rust the root `Cargo.toml` promises (`rust-version`), and a check of the examples |
| deny | `cargo deny` over `deny.toml` |

Other workflows: `plan-check.yml` (the planning documents, a check of its own), `nightly.yml`, `browser.yml` and `kubernetes.yml` (each night and by hand), `release.yml` (a `v*` tag,
[releasing.md](releasing.md)). A change of a workflow goes in a pull request of its own.

### Quick runs and full runs

A pull request has the lint, webui, deny and Linux jobs. Windows, macOS and the oldest Rust also run for a push to `main`, for the pull request of a `publish/...` branch, and for a run by hand
without `quick` (`gh workflow run ci.yml -f quick=true` asks for the quick one). They are the same tests. A change that touches files, windows, installation or anything particular to one system is
run whole before it is merged.

### The tests in parts

GitHub's machines share out the tests of each system: `cargo xtask ci test --part NAME` (`xtask/src/parts.rs`, `.github/workflows/tests.yml`).

| Part | Packages |
|---|---|
| `engine-1`, `engine-2` | the tests inside `bicraft-engine`, half each |
| `engine-tests` | `bicraft-engine-tests` |
| `apps` | the crates above the engine, `bicraft-scan` and `xtask`; the doctests; on macOS, the window test |
| `rest` | every crate that no other part names, so a new one too |

- Each part compiles its own crates. Alone, they would be built with fewer features than in the whole workspace, and the tests behind those features would vanish unseen: `parts::arguments` asks
  `cargo tree` for the missing features and adds them, or fails.
- `main` is protected by the names `test (ubuntu-latest)`, `test (windows-latest)`, `test (macos-latest)` and `MSRV (ubuntu-latest)`. Keep these names, and keep these jobs running always: a skipped
  check counts as passed.
- Tests of `xtask` hold that no package is in two parts, that every slice is there, that one part runs the doctests, and that the workflow lists every part.

### Toolchains, caches and pinned actions

- `RUST_TOOLCHAIN` is pinned in each workflow; change them all together. The nightly run tries the gate on the latest stable Rust, which shows what a change of version brings.
- The version of cargo-nextest is in three places: `NEXTEST_VERSION` in `xtask/src/ci.rs`, `.config/nextest.toml` and the workflows.
- Only pushes to `main` save the caches of compiled dependencies; pull requests read them. `CACHE_VERSION` starts them afresh.
- Every action is named by its commit, its tag in a comment. Dependabot proposes the new ones each week, and the crates in groups.

### Kubernetes

`kubernetes.yml` builds the image and tries both charts in a throwaway cluster, each night, by hand, and on a push to a `ci/kube*` branch: `cargo xtask deploy kind-smoke` and
`cargo xtask deploy controller-smoke` ([kubernetes.md](kubernetes.md#validation)). Nothing is published. The static check, `cargo xtask deploy check`, needs no cluster.

## The tests

The tests run with [cargo-nextest](https://nexte.st) when it is installed, each test in its own process, and with `cargo test` otherwise. nextest does not run doctests: the gate runs them after.
Install the version that CI uses: `cargo install cargo-nextest --version 0.9.150 --locked`.

Tests that need local files print a note and pass without them: `BICRAFT_TESTDATA` (real reports, never committed), `BICRAFT_CORPUS` (the pinned corpus, [corpus.md](corpus.md)). No test of the gate
needs a Microsoft program. `cargo xtask idp-check` tries the sign-in against real identity providers, by hand ([auth.md](auth.md#checked-against-real-providers)).

### Where a new test goes

- **Beside the code** when it needs a private item: a `mod tests` block, or a `*_tests.rs` file.
- **In the crate's integration tests** otherwise, as a module of a binary that exists.
- A test guards a behaviour that a plausible change could break. A correction of a defect comes with a test seen to fail without it.
- A fake server sets `TCP_NODELAY` on the connections it accepts; without it, each answer waits for the client's delayed acknowledgement.

### Where engine tests go

A test that drives the engine through its public side (`Session::execute`, the public fields of `Session`, `COMMANDS`) goes in `crates/engine/tests/`, in the binary of its area:

| Binary | Area |
|---|---|
| `model` | model edits, undo history, imports, partitions, Power Query, data sources, DAX queries, the calendar |
| `report` | report commands, checks and repairs, themes, interactions, filters, the snapshot |
| `files` | saving, converting, comparing, recovery, damaged files; the corpus, the layout oracle, real reports |
| `commands` | the command table, the place of each button, the roles of the server mode |
| `hostile_params`, `fuzz_smoke`, `work_counts` | a process of their own: a panic hook, a name the nightly run looks for, an allocator that counts |

It stays in `crates/engine/src/` only when it needs a private item: the store, the evaluator's switches, a `#[cfg(test)]` hook. When only some tests of a file need one, the file is split in two of
the same name, as `crates/engine/src/save_tests.rs` and `crates/engine/tests/files/save_tests.rs`.

Each `main.rs` mounts its files under the module path they would have inside the crate, so a test keeps its name when it moves: the filters of `.config/nextest.toml` and `xtask/src/heavy.rs` go by
name. A test names the engine's folder `crate::ENGINE`, not `CARGO_MANIFEST_DIR`.

### A few of the engine's tests

`cargo xtask engine-test FILTER...` builds and runs the engine's unit tests whose file or name holds a `FILTER`, without compiling the others; `--changed`, or no filter, takes those of the
engine's files that git says changed. `--list` names them and builds nothing. It is for the time of the work and replaces no check: it says how many tests it left out, and fails when nothing ran.

- It works on a copy of the workspace, `<target>/engine-test`, with a build folder of its own: in a folder shared with the workspace, cargo can run the tests of an older build and say they
  passed. The first run compiles the dependencies again; removing the folder frees the space. Two runs with one target folder take turns.
- `--memory 6G` (Linux, with systemd) stops the build and the tests at that size. The engine is compiled without optimization there, so a test that watches the time can differ.
- The tests of `crates/engine/tests` are not among them: `cargo test -p bicraft-engine-tests`.

### The engine's tests are a package of their own

`crates/engine-tests/Cargo.toml` (`bicraft-engine-tests`) names the binaries of `crates/engine/tests/`. A build profile gives one optimisation level to a whole package: the engine needs to be
optimised, the code of its tests does not and compiles much sooner without. This works above the engine only. A crate below it stays optimised, because the engine reuses the copies of generic code
that the crates below already hold, and would run slow ones in its own loops.

### Few test binaries

Each file of `tests/` is a binary by default, and each links the crate and all below it. So `bicraft-mcp`, `bicraft-cli`, `bicraft-webdata` and `bicraft-engine-tests` set `autotests = false`, and
their files are modules of a few binaries. In the first three it is `tests/it/main.rs`, and a test's name starts with its file's: `cargo test -p bicraft-mcp --test it http_tls`.

- `every_test_file_is_in_a_binary` (`testsupport/binaries.rs`) fails for a file that no binary holds: its tests would never run.
- A file that changes something of the whole process stays a binary of its own: `http_weeks` and `http_policy_years` move the clock, `http_attack` and `http_docviews` set the memory limit.
- A helper of `testsupport/` is mounted once in a binary, in its `main.rs`.
- A test that starts itself again in a child process names itself with `module_path!()`: a name written out matches nothing once the file is a module, and a run of no test passes.

### Settings of the test runner

`.config/nextest.toml` has three profiles: `default` (by hand), `ci` (the gate: every failure is collected, a report in `target/nextest/ci/junit.xml`) and `heavy` (the nightly run).

- **Time.** A test is stopped after five minutes, after ten for those named in the file, after twenty in `heavy`, forty there for the same ones: an override of `default` holds in the other profiles until they have their own.
- **The longest tests start first** (`priority`). A long test that starts last has the whole run wait for it: name a new test of more than half a minute there.
- **Alone** (`threads-required = "num-cpus"`): the tests whose limit is elapsed time, those of the window's speed among them.
- **Eight at a time** (test group `wgpu`): the tests that open the graphics card.
- A setting for the gate is written twice, for `default` and for `ci`.

### Tests on a busy machine

The gate shares its machines, so a test must not take a busy machine for a fault.

- **Wait for the event**, never for a time: the server's gauges `bicraft_concurrent_reads` and `bicraft_tool_calls_queued`, a file that arrived. The limit of such a wait only catches a hang: give it
  a minute.
- **Move the clock** instead of sleeping: `HttpConfig::idle_clock` moves only when told to.
- **A limit on a computation** goes through `testsupport/pace.rs`: over its budget the work is done again beside a fixed piece of work, which says how much slower the machine is just then.
- **One limit per server** in a test of several limits, the others left wide.
- **Nothing of the person's.** The gate turns off the caches kept between sessions (`BICRAFT_TABLE_CACHE`, `BICRAFT_AGG_CACHE`). A test that counts loads gives its session a folder:
  `Session::set_kept_folder`.
- **A minute for each visual** (`BICRAFT_VISUAL_SECONDS=60`) instead of five seconds, after which a visual shows a refusal instead of its data. By hand on a busy machine, set it too.
- **Not for the disk.** The gate sets `BICRAFT_TEST_UNSYNCED`: `bicraft_env::files::sync` then returns at once, in a build with the feature `unsynced-tests`. Only tests may ask for that feature;
  `only_tests_may_leave_their_files_to_the_system` holds it.

### The engine's work, counted

A busy machine says nothing true of a query's time, so no time is a gate. The test `work_counts` counts what the evaluator does instead, for some sixty questions over four models of 200,000 rows,
and compares with a reviewed file, `crates/engine/tests/work_counts/counts.txt`.

- **Counted**: scans, passes over a column, blocks and values read, rows, steps of the evaluator, rows taken one by one, bytes allocated. `fast` or `general` says which path answered.
- **Red**: over a tenth more than the file for any count, small amounts apart (`COUNTED` in its `main.rs`), or `general` where the file says `fast`. A question that costs less is only told.
- **Accept**: `cargo xtask work-counts --accept` writes the file. The commit says why a count grew. Accept a gain too, so that it is kept. A new question is its name and its DAX in the file, then
  that command.
- **Several threads**: each question is asked again by four threads, which may not read over a tenth more values than one: work that two of them do twice is red, whatever the file says.
- **Files**: what loading, saving, opening and a refresh allocate is counted over three models, on one thread, against `counts_of_files.txt`, by the same rule and the same command.
- **What counts do not see**: the same work done by slower code, and the time threads wait for one another. `cargo xtask work-counts --instructions`
  counts the processor's instructions of an optimised build under valgrind, on Linux, against `instructions.txt`. It compares only with the compiler and processor family the file names: accept it
  again when the toolchain moves.
- The kernels count under the feature `count-work` of `bicraft-scan` (`crates/scan/src/count.rs`), which only this package turns on: a published program has none of it.
- The drawn models come from `xtask/src/engine_unseen/models.rs`. When the drawing changes, count the old questions over the old drawing first, with the engine of the day: what grows there is the
  engine's.

### The tables of a second session

A project opened again reads its tables from the folder that keeps them instead of loading them ([memory-and-files.md](memory-and-files.md)). With `BICRAFT_TABLE_READ_BACK=1`, every table a session
takes in is written as that folder has it, read back and used so, with nothing put on the disk. Any test runs so, and the nightly run does all those of the engine:
`BICRAFT_TABLE_READ_BACK=1 cargo test -p bicraft-engine`.

### Every page, by the judge too

What a page shows is compared between the plan by blocks and [the judge of the tests](engine.md#the-judge-of-the-tests), visual by visual, by two tests of `bicraft-engine`: `pages_both_ways_tests`,
and `pages_tests` for tables read from a source. The comparison is in `testsupport/both_engines.rs`.

- **How.** A visual is evaluated on several threads, so the test runs itself twice, a process for each (`BICRAFT_JUDGE`), and compares what the two wrote: values, order, formats, colours, totals,
  errors. Doubles may differ by their last digits, whole numbers may not. What the judge gives up, past 20,000 combinations or its time, and the plan answers is counted apart.
- **What.** The templates, the reports of the corpus, the guide and the fixtures, and pages drawn from a seed: as opened, saved and opened again, refreshed, and after each kind of gesture, inside
  decomposition trees and key influencers, on buttons and on the drills a reader keeps too.
- **More**: `BICRAFT_BOTH=all` does each gesture on every visual; `BICRAFT_BOTH_FILES=FOLDER` draws the reports of a folder too; `BICRAFT_BOTH_CASE=TEXT` keeps those whose name has a text;
  `BICRAFT_BOTH_SHOW=N` prints N differences.

### Screenshots of the desktop app

The tests of `bicraft-desktop` behind the feature `gpu-tests` draw the window with wgpu and save pictures in `BICRAFT_DESKTOP_SHOTS`. They need a graphics card or a software one (on Ubuntu, the package `mesa-vulkan-drivers`). The gate does not
run them; `cargo xtask heavy` ends with them, after `tests::gpu_adapter_probe` has found a card, and says so when it skips them. A change of the interface runs them by hand:
`BICRAFT_DESKTOP_SHOTS="$PWD/target/shots" cargo nextest run -p bicraft-desktop --features gpu-tests`.

### The browser tests

`apps/bicraft-cli/tests/browser_control.rs` runs the browser app in real browsers, without a graphics card and without Node: the control channel, the keys and the elements a screen reader is given,
the clipboard, a report embedded in another site's page, its figures under two roles, two editors for a day (`editors.rs`), a page left open for days (`day.rs`), the first click (`clicks.rs`), a
phone (`phone_opens.rs`), the Performance analyzer with the page's own drawing times, and the older HTML page (`html_page.rs`). Each test is there once per browser: `chromium::`, `firefox::`, `webkit::`.

They are ignored by default, because they need a `bicraft-cli` with the browser app inside, and a browser:

```sh
cargo install wasm-bindgen-cli --version <the one in Cargo.lock> --locked --root "$TOOLS"
BICRAFT_WEBUI_TOOLS="$TOOLS" cargo xtask webui              # writes <target>/webui
export BICRAFT_WEBUI_DIR="$PWD/target/webui"                # embedded when the tests are built (absolute path)
export BICRAFT_CHROMIUM=/usr/bin/google-chrome
export BICRAFT_FIREFOX=/usr/bin/firefox BICRAFT_GECKODRIVER=/usr/bin/geckodriver
export BICRAFT_WEBKIT_DRIVER=/usr/bin/WebKitWebDriver       # needs a display: xvfb-run -a
export BICRAFT_BROWSER_REQUIRED=chromium,firefox            # a missing one fails (1: all three)
cargo test -p bicraft-cli --test browser_control -- --ignored --test-threads 1 chromium::
```

- A test whose browser is missing prints a note and passes, unless `BICRAFT_BROWSER_REQUIRED` names it.
- Chromium is driven by its DevTools protocol (`browser_control/cdp.rs`), the others by WebDriver (`browser_control/webdriver.rs`). Use the browsers' own releases: Playwright's builds do not speak
  WebDriver.
- Firefox without a graphics card has no WebGL 2 headless, and the app says that it cannot start. `BICRAFT_FIREFOX_WINDOW=1 xvfb-run -a cargo test …` runs it in a window, drawn by Mesa (`libgl1-mesa-dri`, `libegl1`).
- `BICRAFT_BROWSER_SHOTS=DIR` keeps the pictures. `BICRAFT_EDITOR_ROUNDS`, `BICRAFT_DAY_ROUNDS` and `BICRAFT_CLICK_ROUNDS` ask for more rounds.
- `browser.yml` runs those of Chromium each night. Firefox and WebKitGTK are run by hand before a release.

### The desktop app in a real window

Most tests never open a window. Two do, where a window can be shown:

- **`macos_dialog`** (`apps/bicraft-desktop/tests/macos_dialog.rs`), on macOS with `BICRAFT_MACOS_GUI_TEST=1`: the app must stay up while a native file dialog is shown and the system's main loop
  runs inside it. The app's own dialogs must live, and a blocking dialog must abort: the aborts in the log are expected, and a blocking dialog that lives fails the test, which would no longer see
  the fault. A file dialog is therefore never opened by a blocking call inside a frame (`bicraft_desktop::dialogs`).
- **The window check of the release** (`window` in `xtask/src/dist/smoke.rs`), with `BICRAFT_SMOKE_WINDOW=1`: the packaged app is started, opens a report, changes view, gives a screenshot, and must
  still be running at the end.

A GitHub machine may have no graphics surface; both say so in their message, so that it is not taken for a fault of BIcraft.

## Build profiles, and what the build spends

The root `Cargo.toml` holds them, with the reason of each setting beside it.

- **The workspace** is built at `opt-level = 1` for development and tests: the storage engine, the evaluator, the codecs and the fuzz loops are far too slow unoptimised. Dependencies are at 2,
  compiled once.
- **At 0**: the crates above the engine and others whose tests compute little, `bicraft-engine-tests`, `bicraft-tsbuild`, `xtask`, and the procedural macros, which only the compiler runs. Each is
  listed by name.
- **Overflow checks and debug assertions stay on.** The rule that nothing crashes rests on the tests panicking on an overflow; the step `profiles` (`xtask/src/profiles.rs`) refuses a profile that
  turns them off.
- Panics keep their file and line. For a debugger: `CARGO_PROFILE_DEV_DEBUG=true`.
- The published programs have profiles of their own: `release`, `dist`, `webui`.

**What the build spends.** The build costs more than the tests, and the engine sets it. It is compiled as a library and again with its own tests, because one `#[cfg(test)]` test inside a crate is
enough for that.

- Thin local link-time optimisation is off (`lto = "off"`) and a crate is cut in 8 parts (`codegen-units = 8`): the same code is generated fewer times. For incremental work on the engine set
  `CARGO_PROFILE_DEV_CODEGEN_UNITS=256`.
- The gate builds `--lib --bins --tests`. The examples hold no test, and clippy checks that they compile.
- One binary fewer is one link of the whole engine fewer.

## The nightly run

```text
cargo xtask heavy [--list | --filter-out | --part N/M]
```

It runs what the gate leaves out: the heavy tests, the long runs, the counted instructions, then the screenshots of the desktop app. It needs cargo-nextest and uses the gate's build. `nightly.yml`
shares it between three machines on Linux and five on Windows (the last part has everything but the long runs; on Linux it has valgrind, for the counted instructions, and a graphics card in software, for the screenshots). The long runs with other limits, for which the engine is compiled again, are together in one part. It also runs the whole gate on the
latest stable Rust. `--list` prints both lists below,
`--filter-out` the filter of the gate's tests. A failing run prints its seed or saves its input: replay it with the same variables.

The lists are `HEAVY` and `LONG_RUNS` in `xtask/src/heavy.rs`. The test `the_doc_lists_the_nightly_path` fails when this page does not name each of them.

A job of its own compiles the library tests of `bicraft-engine` for 32 bits, where a size holds 4 GiB at most, as in a browser: limits written for 64 bits become 0 there, and a place past the last
row fits where it should not. By hand, on a 64-bit Linux with `gcc-multilib` and `g++-multilib`:

```sh
rustup target add i686-unknown-linux-gnu
cargo nextest run -p bicraft-engine --lib --target i686-unknown-linux-gnu --no-fail-fast
```

### The heavy tests

A test is left out of the gate only when a test of the gate covers the same behaviour at a smaller size, which its entry names. All four are in `bicraft-ui`:

- `tests::speed_ui_tests::a_million_row_report_stays_responsive`
- `tests::every_surface_ui_tests::every_surface_in_every_language_and_theme_in_the_smallest_window`
- `tests::every_surface_ui_tests::every_surface_in_every_language_and_theme_in_a_large_window`
- `tests::every_surface_ui_tests::every_surface_in_every_language_and_theme_at_150_percent`

### The long runs

A test of the gate that takes its size from the environment runs again with about ten times as much. The comparisons of figures come first in the list, so that a run cut by its time has made them.

The mutated inputs of each `fuzz_smoke` binary:

| Nightly setting | Packages |
|---|---|
| `BICRAFT_FUZZ_SMOKE_ITERS=1500` | `bicraft-vertipaq`, its test `waiting_columns` alone: each input stands for many rows |
| `BICRAFT_FUZZ_SMOKE_ITERS=6000` | `bicraft-layout`, `bicraft-pbir`, `bicraft-engine-tests`, `bicraft-powerpivot` |
| `BICRAFT_FUZZ_SMOKE_ITERS=15000` | `bicraft-render`, `bicraft-tsbuild`, `bicraft-rdl`, `bicraft-duckdb` |
| `BICRAFT_FUZZ_SMOKE_ITERS=20000` | `bicraft-mcp`, `bicraft-lsp`, `bicraft-access` |
| `BICRAFT_FUZZ_SMOKE_ITERS=30000` | `bicraft-pbix`, `bicraft-data`, `bicraft-xpress8`, `bicraft-diff` |
| `BICRAFT_FUZZ_SMOKE_ITERS=60000` | `bicraft-metadata`, `bicraft-bpa` |
| `BICRAFT_FUZZ_SMOKE_ITERS=100000` | `bicraft-tmdl`, `bicraft-xpress9`, `bicraft-controller`, `bicraft-oracle` |
| `BICRAFT_FUZZ_SMOKE_ITERS=150000` | `bicraft-abf`, `bicraft-sqlite`, `bicraft-rdata` |
| `BICRAFT_FUZZ_SMOKE_ITERS=200000` | `bicraft-tmsl`, `bicraft-web`, `bicraft-db2`, `bicraft-exasol`, `bicraft-hana`, `bicraft-mysql`, `bicraft-postgres`, `bicraft-sqlserver`, `bicraft-http`, `bicraft-webdata`, `bicraft-parquet` |
| `BICRAFT_FUZZ_SMOKE_ITERS=300000` | `bicraft-auth`, `bicraft-scripts` |
| `BICRAFT_FUZZ_SMOKE_ITERS=400000` | `bicraft-dax`, `bicraft-locale`, `bicraft-hive` |
| `BICRAFT_FUZZ_SMOKE_ITERS=500000` | `bicraft-opc`, `bicraft-amazons3`, `bicraft-athena`, `bicraft-azstorage`, `bicraft-bigquery`, `bicraft-clickhouse`, `bicraft-cosmosdb`, `bicraft-databricks`, `bicraft-deltasharing`, `bicraft-fhir`, `bicraft-kusto`, `bicraft-opensearch`, `bicraft-resourcegraph`, `bicraft-salesforce`, `bicraft-snowflake`, `bicraft-trino`, `bicraft-xmla`, `bicraft-ldap`, `bicraft-vertipaq` |

The random comparisons and the rest. `BICRAFT_FUZZ_SEED=N` draws other cases (`BICRAFT_UNSEEN_SEED` for `unseen_tests`):

| Package | Tests | Nightly setting |
|---|---|---|
| `bicraft-engine` | `batch::seams_tests`, wherever the loops are cut | `BICRAFT_FUZZ_CASES=3000` |
| `bicraft-engine` | its test `the_plan_answers_the_same_wherever_its_loops_are_cut`, over tables that cross the program's own sizes | `BICRAFT_FUZZ_ROWS=140000` `BICRAFT_FUZZ_CASES=240` |
| `bicraft-engine` | `storage_fuzz`, `aggs_tests`, `percentiles_tests`: the store and the aggregations against the judge | `BICRAFT_FUZZ_CASES=2400` |
| `bicraft-engine` | `same_tests`: every fast path against the general one | `BICRAFT_FUZZ_CASES=2400` |
| `bicraft-engine` | `same_tests::more`: every kind of visual, roles, and little memory | `BICRAFT_FUZZ_CASES=1200` |
| `bicraft-engine` | its test `every_fast_path_answers_as_the_general_evaluator`, over the models the gate leaves out | `BICRAFT_FUZZ_SEED=1514012673` `BICRAFT_FUZZ_CASES=84` |
| `bicraft-engine` | `visual_query_tests`: every kind of visual against the query that says the same | `BICRAFT_FUZZ_CASES=3` `BICRAFT_FUZZ_SEED=13280001` |
| `bicraft-engine` | `unseen_tests`: models drawn from a seed | `BICRAFT_UNSEEN_MODELS=17` `BICRAFT_UNSEEN_ROWS=600` |
| `bicraft-engine` | the random comparisons of the plan by blocks, under drawn cuts | `BICRAFT_FUZZ_CUTS=2` |
| `bicraft-engine` | the same and `batch::limits_tests`, with the sizes that ship (read when the engine is compiled) | `BICRAFT_REAL_LIMITS=1` `BICRAFT_FUZZ_SEED=10600001` `BICRAFT_FUZZ_CASES=960` |
| `bicraft-engine` | the same over larger tables | `BICRAFT_REAL_LIMITS=1` `BICRAFT_FUZZ_SEED=10600002` `BICRAFT_FUZZ_ROWS=140000` `BICRAFT_FUZZ_MEMBERS=20000` `BICRAFT_FUZZ_CASES=48` |
| `bicraft-engine` | `cells_tests`: the cells of a visual at once and one by one | `BICRAFT_FUZZ_CASES=800` |
| `bicraft-engine` | the store, the first rows and a sorted export at full size | `BICRAFT_RANK_PRODUCTS=1000` `BICRAFT_TOPN_ROWS=20000` `BICRAFT_EXPORT_ROWS=30000` |
| `bicraft-engine` | `odd_calendars_tests`: every time function | `BICRAFT_CALENDARS=all` |
| `bicraft-engine` | `batch::hostile_tests` ([below](#hostile-questions)) | `BICRAFT_HOSTILE_CASES=20000` |
| `bicraft-engine` | `rls_large_tests`: readers held to roles on large models | `BICRAFT_RLS_ROWS=30000000` |
| `bicraft-engine` | `pages_tests` | `BICRAFT_BOTH=all` |
| `bicraft-engine` | `pages_both_ways_tests` | `BICRAFT_BOTH=all` `BICRAFT_FUZZ_CASES=36` |
| `bicraft-engine`, `bicraft-engine-tests` | every test, on tables written and read back | `BICRAFT_TABLE_READ_BACK=1` |
| `bicraft-engine-tests` | `undo::tests`: random commands undone and redone | `BICRAFT_FUZZ_CASES=1095` |
| `bicraft-engine-tests` | `merge::pairs`: two changes merged both ways round | `BICRAFT_FUZZ_CASES=1200` |
| `bicraft-engine-tests` | `two_programs_tests`: two programs and Git on one file | `BICRAFT_FUZZ_CASES=1000` |
| `bicraft-engine-tests` | `chains_tests`: files through every format and back | `BICRAFT_GENERATED_CASES=3000` |
| `bicraft-tmdl` | `tests/generated.rs`: generated files written and read back | `BICRAFT_GENERATED_CASES=5000` |
| `bicraft-tmsl` | `tests/generated.rs`: generated files written and read back | `BICRAFT_GENERATED_CASES=20000` |
| `bicraft-pbir` | `tests/generated.rs`: generated files written and read back | `BICRAFT_GENERATED_CASES=1500` |
| `bicraft-layout` | `tests/generated.rs`: generated files written and read back | `BICRAFT_GENERATED_CASES=3000` |
| `bicraft-diff` | `tests/generated.rs`: each property edited in a generated file is seen | `BICRAFT_GENERATED_CASES=6000` |
| `bicraft-pbip` | `tests/generated.rs`: generated files written and read back | `BICRAFT_GENERATED_CASES=1000` |
| `bicraft-pbix` | `tests/generated.rs`: generated files written and read back | `BICRAFT_GENERATED_CASES=600` |
| `bicraft-pbixwriter` | `tests/generated.rs`: generated files written and read back | `BICRAFT_GENERATED_CASES=2000` |
| `bicraft-engine-tests` | `schemas_tests`: every file written, against the published schemas | `BICRAFT_SCHEMA_RUN=all` |
| `bicraft-scan` | `seams_tests` | `BICRAFT_SEAM_DRAWS=40` |
| `bicraft-scan` | `kernel_tests`: the kernel against a plain loop | `BICRAFT_KERNEL_CASES=640` |
| `bicraft-scan` | distinct values past the rows held at once | `BICRAFT_SCAN_ROWS=34000000` |
| `bicraft-data` | `m::tests_same`: files read packed and value by value | `BICRAFT_FUZZ_CASES=6000` |
| `bicraft-ui` | random input over the window | `BICRAFT_UI_SOAK_ACTIONS=1500` |
| `bicraft-desktop` | the window left open for days | `BICRAFT_DAY_ROUNDS=60` |

## macOS and Windows

The programs build and pass their tests on the three systems. A writer gives the same bytes on each: watch path separators, the case of names, and line ends (`.gitattributes` pins those of the
fixtures).

- **macOS** is built and tested on GitHub's machines only: the maintainers have no Mac, and the licence of Apple's SDK does not allow building for it elsewhere. What is left to try on a real one is
  in [G133](../gaps-open.md#g133-macos-built-on-githubs-runners-only-2026-12-02).
- **A check from another system** catches a missing `cfg` branch: `rustup target add aarch64-apple-darwin`, then `cargo check --workspace --all-targets --all-features --target aarch64-apple-darwin`.
  It links nothing, so the crates with C sources only need a compiler that writes empty files: point `CC_aarch64_apple_darwin`, `CXX_aarch64_apple_darwin` and `AR_aarch64_apple_darwin` at such a
  script. The same works for Windows from Linux.
- **Windows** looks at each file written: tests that write hundreds of projects take minutes there, hence their longer limit in `.config/nextest.toml`.
- **The Linux gate from Windows**: `cargo xtask wsl [ci|test|layers|heavy]` runs that command in the `Ubuntu` distribution of WSL, with its build in `~/target/bicraft` or in
  `BICRAFT_WSL_TARGET_DIR`. Give each checkout its own folder: a test binary built from another one can be reused, and then looks for its files there.
- GitHub builds the tests without debug information (`CARGO_PROFILE_DEV_DEBUG=0`). A panic still names its file and line.
- Windows and Microsoft's programs serve as development oracles only, never in a test that must pass elsewhere.

## Documents, assets and dependencies

### The documented commands

`cargo xtask doc-commands [--bin PATH] [--only TEXT] [--list]` checks that what the documents say to run works. It is not in the gate: run it when a page or a command changes; `nightly.yml` runs it too. It reads the README,
`docs/` (without the gaps and the history) and `skills/`:

- each `bicraft-cli` line and each JSON call of a fenced block is **run** on small synthetic files (`xtask/src/doc_commands/fixture.rs`; `docs/guide/data/` for the user guide);
- a command named in the text is **checked**: its subcommand, options and parameters must exist. The programs' own help is checked too;
- every command must be explained in some page, and every option of the server must have its row in `docs/server/settings.md`;
- a name in bold in the user guide is a phrase of the interface. Names of the data go in code spans.

An example that needs more than files says so in the first line of its fence: `needs-server`, `needs-database`, `needs-app` or `needs-files` after the language. It is then checked and not run, but
for a server that can be one of this computer: `bicraft-cli serve …` is started on free ports (`server.rs`), and the `curl` lines after it are sent there with a reader's token. What a line says
it answers (`# ok` beside it, `# {…}` under it) is compared. A server with a certificate, an identity provider or files of the machine is not started.
`<!-- output of: … -->` before a block names the command that prints it. `KNOWN` in `xtask/src/doc_commands/mod.rs` holds the program's own defects, each in a gap.

### Planning documents

`cargo xtask plan-check [--check | --write] [--base REF]` is run at each merge and by a workflow of its own:

- every row of `docs/gaps.md` has its entry in `docs/gaps-open.md`, and every open entry its row; no gap is both open and closed;
- every relative link and every `#anchor` of the Markdown leads somewhere. A link to a folder left out of the public tree (`oracles/`) counts as broken;
- the numbers of gaps in `ROADMAP.md` and `docs/gaps.md` are right (`--write` writes those of the roadmap), and the scores of `docs/standing.md` cite open gaps;
- when `docs/gaps.md` changed, `docs/history/roadmap-log.md` has a new first line.

### Assets and dependencies

- **`cargo xtask assets`**: a folder of answers recorded from another program (`expected.json`) has a `SOURCE.txt`; every logo, icon, picture, template, map and font of the project has a row in `ATTRIBUTION.md` that names it by its path, its folder or a pattern (`ASSET_DIRS`,
  `FONT_DIRS` and `FILES` in `xtask/src/assets.rs`). A row that names a file that is gone fails too. Scripts and page sources live only in the folders of `SCRIPT_PLACES`: tooling is Rust.
- **`cargo xtask deny`** checks `deny.toml` when cargo-deny is installed: permissive licences only, exceptions for one crate each with its reason, crates.io as the only source, no known
  vulnerability, no `ring` (one cryptography provider). No advisory is ignored; one that would be says why it does not reach BIcraft. An advisory published today can fail the job with no change in
  the tree.
- **`cargo xtask sbom [--out FILE]`** writes the bill of materials of the two published programs (CycloneDX 1.5): the crates of the release targets without the dev ones, with their licence, address
  and checksum, and what the Linux AppImage carries. Same bytes on every run; it is dated only from `SOURCE_DATE_EPOCH`. The release workflow attaches it.

## Fuzzing

Input files are hostile: a reader gives a value or an error for any input, without a panic, a hang or memory without bound. Two layers check it, with the same logic on the same input, so what one
finds the other replays:

| Layer | Where | Runs |
|---|---|---|
| Smoke tests | `tests/fuzz_smoke.rs` of the crate | on stable Rust, in the gate; all of them again at night with more inputs (`every_smoke_test_runs_longer_at_night`) |
| cargo-fuzz targets | `fuzz/fuzz_targets/`, their bodies in `fuzz/src/lib.rs` | on Linux with nightly Rust, by hand |

### The smoke tests

Each runs its seeds, then changed ones, through the reader. The engine of the changes is `testsupport/smoke.rs`, mounted by a `#[path]`: bits, bytes, lengths, pieces of other seeds, words of a
dictionary. The inputs are the same on every run and system, drawn from the target's name.

A run fails when an input panics, takes over 3 seconds (`SLOW_INPUT`, judged by `testsupport/pace.rs`), or makes no progress for a minute (`HANG`). The input is saved as
`bicraft-fuzz-smoke-<target>-crash.bin` (`-slow`, `-hang`) in the system's temporary folder.

| Variable | Does |
|---|---|
| `BICRAFT_FUZZ_SMOKE_ITERS=N` | N changed inputs for each target |
| `BICRAFT_FUZZ_REPLAY=PATH` | one saved input and nothing else (an absolute path, and the test's name on the command line) |
| `BICRAFT_FUZZ_SEED_DIR=DIR` | writes the seeds to `DIR/<target>/`; with no changed input (`BICRAFT_FUZZ_SMOKE_ITERS=0`), this makes `fuzz/corpus/` |

- Small changed inputs do not show a time that grows with the square of the size. A reader also gets long inputs, once each: `smoke::long`, as in `long_documents` and `long_expressions`.
- When a checksum, a signature or a compression would refuse every change at once, make the changes after it, as `xpress9_blocks` and `package_ranges` do.
- A format that plain changes seldom reach makes its inputs its own way: `smoke::run_made` takes what makes them, and everything above holds (`bicraft-access` changes the pages that the reader reads).
  What is drawn while an input is read comes from `Rng::of` the input, so that a replay draws the same.
- Private readers of the engine are fuzzed inside it: `kept_files` (`crates/engine/src/preview_fuzz.rs`) for the files kept in the person's cache folder (what is known of columns too), `column_parts` for columns cut in parts.

### The cargo-fuzz targets

`fuzz/` is a workspace of its own, outside the root one. `cargo +nightly fuzz list` names the targets. The input is raw bytes, text, or one of two framings, written alike in `fuzz/src/lib.rs` and
`testsupport/smoke.rs`: `frames` (a length before each piece but the last) and `docs` (named documents).

```sh
rustup toolchain install nightly --profile minimal && cargo install cargo-fuzz --locked
mkdir -p ~/fuzzwork/corpus/tmdl_read ~/fuzzwork/artifacts/tmdl_read
cd fuzz
cargo +nightly fuzz run --target-dir ~/target/bicraft-fuzz tmdl_read ~/fuzzwork/corpus/tmdl_read corpus/tmdl_read -- \
  -max_total_time=300 -rss_limit_mb=1536 -timeout=10 -artifact_prefix=$HOME/fuzzwork/artifacts/tmdl_read/
```

- New inputs go to the first folder, outside the repository. `fuzz/corpus/` holds our own seeds only: **never a client's file**. `access_read` has none: give it `crates/access/tests/data`. Nor has
  `macro_files`: write its seeds with `BICRAFT_FUZZ_SEED_DIR` first.
- Targets that hold the engine need more than 10 GB for one compiler process. On a machine of 16 GB: `-s none`, `CARGO_PROFILE_RELEASE_OPT_LEVEL=1`, nothing else built meanwhile.
- `mcp_handle` drops every message with a word such as `open`, `save`, `file` or `path` (`FS_WORDS`), so that fuzzing never touches a file. `fs_messages_are_filtered` checks the filter.

### Add a target

1. Write the smoke test in the crate: seeds that read, a dictionary, small limits, a count of inputs that takes a few seconds. Check more than "no panic": what reads is within its limits, and a
   model or report that reads is written and reads again.
2. Put a body that both layers use in the crate (`fuzz`) or in `testsupport/`, or write it alike in both.
3. Add the function to `fuzz/src/lib.rs`, the file in `fuzz/fuzz_targets/`, its `[[bin]]` in `fuzz/Cargo.toml`, and the seeds to `fuzz/corpus/<target>/`.
4. Add the crate to `LONG_RUNS` in `xtask/src/heavy.rs` and to [the table above](#the-long-runs).

### What the readers cap

A few bytes can stand for gigabytes, so limits are checked before the memory is taken. The finding numbers are those of the [history](../history/fuzzing.md#findings).

| Reader | Limit | Where |
|---|---|---|
| Package | 4 GiB a part, 8 GiB in all (F4); a part gets the room its compressed bytes can fill, not the size its header declares (F18) | `ReadLimits` in `crates/opc/src/package.rs`; `Deferred::most_bytes` |
| ZIP archive received | 50,000 entries, 4 GiB each, 8 GiB in all, expansion of 1,000; the declared count is checked before the directory is read (F8) | `ZipLimits` in `crates/opc/src/extract.rs` |
| `DataModel` part | 1,000 times its size, at least 64 MiB, at most 4 GiB; declared sizes are checked before any decoding (F3) | `DataModelLimits` in `crates/pbix/src/lib.rs` |
| Stored column | 2^24 rows and 1 GiB by default: a run of 8 bytes can stand for any number of rows (F2). A caller that knows the table's rows gives them | `Limits` in `crates/vertipaq/src/lib.rs` |
| XML | the comparisons over attributes and namespaces (F15): call `xml_fits` before a parser | `crates/opc/src/text.rs` |
| DAX | nesting of 128, long chains built balanced | `MAX_DEPTH`, `MAX_HEIGHT` in `crates/dax/src/parser.rs` |
| A visual's sources | 512 files, 16 MiB, nesting of 500 | `crates/tsbuild/src/lib.rs`, `nesting.rs` |
| Best-practice rules | 10,000 rules, texts of 4 MiB | `crates/bpa/src/lib.rs`, `eval.rs` |
| Report images | 16 million pixels; an SVG by its work, nodes and nesting | `crates/render/src/imgs.rs` |

- A count read from a file makes no room before it is checked: against the bytes that are there, and after the checksum when there is one.
- No recursion follows the input without a limit: a stack that overflows ends the program, and nothing catches it.
- Control characters in an HTTP header are refused (`parse_head` in `crates/http/src/lib.rs`).
- What a writer makes must read back. TMDL has no escape inside a fence, so an expression with a line that is only three backquotes is written indented (F1, `crates/tmdl/src/write.rs`).

### Servers that never stop

A server that BIcraft asks is an input too: it can send rows without end, or one byte within each read timeout. Each client ends every loop that the server drives:

- **A deadline for the whole statement.** The clients over TCP read and write through `bicraft_data::wire::Timed`; past the command timeout the next read fails and the connection is dropped. The
  sign-in has the connect and command timeouts together. Snowflake, Databricks and Trino, over HTTP, check theirs before each partition, chunk or page.
- **Rows** stop at the caller's `max_rows`; **sizes** at the client's limits (`max_reply_bytes`, `max_response_bytes`).
- **Progress.** An answer that continues with nothing is an error or an end, not a reason to ask again: `MAX_PARTITIONS` in `crates/snowflake/src/api.rs`, `MAX_CHUNKS` in
  `crates/databricks/src/api.rs`, `MAX_CONTROL` in `crates/exasol/src/ws.rs`.

A new client gets the same tests against its fake server: `drip_proxy` (`crates/data/src/wire/fake.rs`) hands over one byte at a time, as in `a_slow_drip_answer_stops_at_the_command_timeout`,
`hostile_servers_stop_fast` and `hostile_answers_are_bounded_and_cancelled`.

### Hostile questions

The readers of a server write DAX questions, so any question gets an answer or an error in words, within its time and memory. A hook writes down every panic, whichever thread it is on and whoever
caught it.

- `a_question_made_of_any_pieces_…`: questions made of the pieces of others, over empty, blank or extreme models.
- `a_function_given_anything_…`: each function with arguments of any type and size.
- `a_question_of_any_depth_or_width_…`: shapes nested or repeated many times.
- `an_item_within_itself_…`, `a_blank_among_values_…`: faults that were found. `a_question_stopped_at_any_moment_…`: it lets go where it is.
- `preview_eval_batch_lasting_tests.rs`: the same questions again and again, after which no memory, turn or lock stays held.
- `dax_answers` (`crates/engine/tests/fuzz_smoke.rs`): the text of questions changed byte by byte.

All but the last are in `crates/engine/src/`, the first ones in `preview_eval_batch_hostile_tests.rs`. `BICRAFT_HOSTILE_CASES`, `BICRAFT_HOSTILE_SEED` and `BICRAFT_HOSTILE_LIMIT` ask more, others,
or under a limit of memory. When a question ends the program, the file named by `BICRAFT_HOSTILE_TRACE` holds it. The ignored test `what_a_question_takes_is_what_it_reserved` prints what the process
takes beside what the question reserved. What is left: [G1088](../gaps-open.md#g1088-hostile-questions-to-the-plan-by-blocks-what-is-left-2026-12-29).

Commands are held to the same rule by `every_command_survives_empty_and_hostile_params` (`crates/engine/tests/hostile_params.rs`): every command, with values of any kind for each parameter.

### Where a crash goes

1. Make the input smaller: `cargo +nightly fuzz tmin <target> <file>`.
2. Correct the reader, and look for the same mistake in the others.
3. Add a test in the crate that holds the small input, seen to fail without the correction. A binary input also goes to the seeds.
4. A crash that another person could cause on a server is a vulnerability: report it privately ([SECURITY.md](../../SECURITY.md)).

## Speed of the window

These tests time the window itself. Their figures are BIcraft's own; those of the engine are in [benchmarks.md](../benchmarks.md), those of each visual in [visuals-speed.md](visuals-speed.md).

### What is measured

The window is driven without a graphics card and without a window on the screen, its engine and its drawing on their own threads as in the app. A **frame** is one pass of egui and the tessellation
of what it drew. A **latency** goes from the input to its result drawn.

| File of `crates/ui/src/tests/` | Scenarios |
|---|---|
| `speed_ui_tests.rs` | opening, idling, turning pages, dragging and resizing a visual, the Format pane, the formula bar, the Data view, Transform data; the diagram of 300 tables; random input |
| `speed_scroll.rs` | large visuals scrolled far, a sort, a line over every row, a page of 20 visuals, its PDF |
| `day_speed_ui_tests.rs` | each template opened, a full report, the searches; it also counts the pages drawn |
| `gesture_speed.rs` | [the gestures](#the-window-by-gesture-and-the-browser-app) |
| `frame_cost_tests.rs` | [the parts of a frame](#where-the-time-of-a-frame-goes) |

`cargo test -p bicraft-ui --lib speed_ui_tests -- --nocapture --test-threads 1` prints every measure. A window left alone must ask for no frame, which these tests check too.

**The budgets** (`GATE` and `HEAVY` in `speed_ui_tests.rs`) are wide on purpose: they catch a frame that becomes seconds on a busy machine, not a few per cent. The gate asks for a median frame under
250 ms and a result within 10 s, over 100,000 rows; the nightly run uses 1,000,000. Small losses are seen by comparing two builds. A count of work done (pages drawn, values looked up) is a better
guard than a time, wherever one can be had.

### Comparing two builds

```text
cargo xtask ui-speed --base REV [--runs 3] [--same-suite]
cargo xtask ui-speed --clean
```

It builds the suite in release for `REV` and for your tree under `<target>/ui-speed`, runs both by turns, and prints medians, ranges and ratios. A measure is marked `SLOWER` or `faster` only when
the two ranges do not meet and the medians are more than a tenth apart. `--same-suite` drives the older window with today's tests. Run it on an idle machine, before each release and for a change of
the interface; confirm a mark with `--runs 5`, since among so many measures a few come from chance.

`BICRAFT_UI_BENCH_OUT=FILE` saves the measures of one run, and `BICRAFT_UI_BASELINE=FILE` compares the next one with them; neither fails a run.

### The window by gesture, and the browser app

`gesture_speed.rs` times what the hand waits for: pages of 5, 30 and 100 visuals, a table and a matrix under the wheel, the pointer over a dense chart, a long slicer, combo charts, donuts and
waterfalls, a formula beside 200 tables, the theme and the language, a page in French, Arabic and Japanese. It is part of `cargo xtask ui-speed`.

`the_page_by_gesture` (`apps/bicraft-cli/tests/browser_control/gestures.rs`) times the same in a real browser, set up as for [the browser tests](#the-browser-tests). There the page is drawn on the
window's own thread, so the drawing counts in the frame. `BICRAFT_BROWSER_CLI=PATH` measures another build of `bicraft-cli`, `BICRAFT_GESTURE_OUT=FILE` saves the measures,
`BICRAFT_GESTURE_MINUTES=60` goes on for an hour and tells the page's memory.

### Where the time of a frame goes

`frame_cost_tests.rs` times the two parts of a frame on six unlike documents: a page of sixty visuals (`sixty`), a table of many rows (`rows`), a large diagram (`tables`), a very long measure
(`dax`), a page in Arabic (`rtl`) and a report whose data keeps changing (`refreshing`). A change that makes frames cheaper is kept when it holds on three of them and slows no other. To run it:
`cargo test --release -p bicraft-ui --lib frames_of_six -- --nocapture --test-threads 1`.

- `BICRAFT_FRAME_FULL=1` takes the large sizes of [benchmarks.md](../benchmarks.md), `BICRAFT_FRAME_DOCS=sixty,rtl` these documents only, `BICRAFT_FRAME_FILE=PATH` that report too.
- `BICRAFT_FRAME_SHOTS=DIR` draws each document as a picture: the same bytes before and after a change mean that no pixel moved.
- `BICRAFT_FRAME_SECS=S` keeps each document at work for S seconds, for a profiler.

For a profiler, keep the symbols and the frame pointers: `CARGO_PROFILE_RELEASE_STRIP=none`, `RUSTFLAGS="-C force-frame-pointers=yes"`.

What keeps a frame short, and a change must respect:

- The window's thread frees no big value: `crates/ui/src/discard.rs` hands snapshots, pictures and rows to a thread that only frees. Freed on the window's thread, they wait for the allocator's lock.
- A list or a tree lays out the rows in view only, and nothing copies a snapshot or a page in each frame.
- The renderer keeps the formatted rows of the long tables and matrices it drew last (`crates/render/src/kept_grid.rs`), known again by what they come from.
- The renderer keeps the coverage of the texts it drew last (`crates/render/src/runs.rs`), and the page's texture is sent what changed (`show_in` in `crates/ui/src/pages.rs`).

### Opening a file

`apps/bicraft-desktop/src/tests/open_speed_tests.rs` opens a `.pbix` and a `.pbip` that BIcraft wrote, by the window's own path, then takes the opening apart stage by stage.
`BICRAFT_OPEN_BENCH_ROWS=1000000,10000000` times larger files, kept in `BICRAFT_OPEN_BENCH_DIR`; the files of `BICRAFT_TESTDATA` are timed too, named by number only. To run it:
`cargo test -p bicraft-desktop --lib open_speed -- --nocapture --test-threads 1`.

### Starting the app, and timing it

Between the double click and the first page, several things go on at once, and nothing waits that could run beside:

- the graphics cards are opened from the start of `main` on a thread of their own (`crate::graphics`, `apps/bicraft-desktop/src/graphics.rs`), on Windows the longest step;
- the file is read before the window is there (`App::start`);
- the page shown comes first (`publish_opened`, then `publish` in `apps/bicraft-desktop/src/local.rs`): the pages without data, the data of the shown page as it comes, then the other pages and the
  checks. What the person asks for goes before what is left.

`BICRAFT_TIMINGS=FILE` has the app add a line for each step to a file: microseconds, the thread, the step (`crates/env/src/timings.rs`). It names steps, counts and visual types, never a file, a
field or a value: a new step keeps to that. The first 12 frames are told, or `BICRAFT_TIMINGS_FRAMES=N`.

### Long runs of the app

`apps/bicraft-desktop/tests/long_day.rs` plays days of use from a seed: files opened and closed, edits, a source that goes away, a disk that refuses a save, the clock moved, the file written by
another program. After each round every file is closed, no edit is lost, no message is left, and threads, open files and textures are those of the first rounds.
`BICRAFT_DAY_ROUNDS=60 cargo test -p bicraft-desktop --test long_day -- --nocapture`, for 6 rounds in the gate. `BICRAFT_DAY_SEED` replays a day, `BICRAFT_DAY_ACTS` asks for more in each round. To
follow the running app, start it with its control channel and `BICRAFT_TIMINGS`, send it requests in a loop, and read its memory after each round. One window a display: a covered one draws nothing.

## The older HTML page

`the_html_page_by_clicks` and `the_html_page_reads_in_every_contrast` (`apps/bicraft-cli/tests/browser_control/html_page.rs`) work the page of `bicraft-cli view --ui html` in Chromium, as
[the browser tests](#the-browser-tests) do. They need no browser app inside, and go with the page in 0.17.0.

- A mouse turns the pages, takes an item of a slicer, a column, the next level of a chart and up again, and exports a CSV and a PDF. The picture of each visual is compared **with one of the same run**:
  the visuals that a click should change do, the others do not, and undone it leaves the page as it was. No picture is kept, so none belongs to one machine.
- The page is read as on a light, a dark, a high-contrast system and under a system's own colours: no text outside the charts is under 4.5:1.

## Format version watch

`cargo xtask schema-watch [--json] [--no-diff]` tells when Microsoft publishes newer versions of the formats BIcraft writes or reads. It needs the network, so it is run by hand, at the start of a
piece of format work or after a release of Power BI.

It compares `crates/versions` (`WRITTEN`, `KNOWN`), the schemas kept in `crates/pbir/schemas/` and the theme schema (`REPORT_THEME_SCHEMA_VERSION`, the file in `crates/visuals/schemas/`) with what
[microsoft/json-schemas](https://github.com/microsoft/json-schemas) and [microsoft/powerbi-desktop-samples](https://github.com/microsoft/powerbi-desktop-samples) publish. Every version that BIcraft
writes comes from `crates/versions`: never write one elsewhere.

| Status | Exit code | What to do |
|---|---|---|
| up to date, ahead of published | 0 | nothing |
| newer minor | 0 | read the differences. To write it: add the schema to `crates/pbir/schemas/` and `crates/pbir/src/schema_files.rs`, change the constant, correct the tests, open a file in Power BI |
| not published | 1 if we write it | read what changed upstream, and choose a published version |
| NEWER MAJOR | 1 if we write or keep it | extend the reader and the validator, then decide when the writer moves ([pbip.md](../formats/pbip.md)) |
| a new schema of a Power BI folder | 1 | find what writes it, then add it to `KNOWN`, or to `WRITTEN` with a writer |
| no answer from the network | 2 | try again later |

The versions that have no published schema are printed for reference. The network client is behind the feature `net` of `xtask`: the command starts itself again with it, in a build folder of its
own.

The story and the measures: [checks and builds](../history/ci.md), [fuzzing](../history/fuzzing.md), [speed of the window](../history/ui-perf.md), [the older page's former checks](../history/webcheck.md),
[version watch](../history/schema-watch.md).
