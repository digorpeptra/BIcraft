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
skipped without the tool ([webcheck.md](webcheck.md)). The corpus test (`bicraft-engine`,
`corpus`) runs in the gate but checks files only when `BICRAFT_CORPUS` names the pinned corpus
folder; `cargo xtask corpus verify|fetch` checks or downloads it ([corpus.md](corpus.md)).

### The desktop app in a real window (issue #29)

The test suite and the release smoke test's offscreen render never open a window, so the
0.8.0 abort of public issue #29 (the app ended while the native Open dialog was up: winit's
"tried to handle event while another event is currently being handled", then a panic in a
function that cannot unwind) passed every macOS check. Two macOS-only tests now start the real
app in a real window; elsewhere each prints a note and passes:

- **`macos_dialog`** (`apps/bicraft-desktop/tests/macos_dialog.rs`, `harness = false`: eframe
  needs the main thread), run with `BICRAFT_MACOS_GUI_TEST=1`. The app, in the desktop's own
  shell (no settings file, no recovery journal) with the Retail template open, gets Cmd+O as an
  egui key event through eframe's `raw_input_hook` (in-process input, never OS-level input),
  which takes the app's own path to the native Open dialog. While the dialog is up, a second
  thread asks for a repaint every 5 ms for 10 s, then ends the process with exit 0 and prints
  how many wake-ups it sent. It does not reproduce the abort: on GitHub's `macos-15-intel`
  runner (2026-12-16) the 0.8.0 code passed it too (the dialog up, 531 wake-ups in 10 s, no
  abort); the Apple silicon runner was not available that day. Wake-ups alone do not reach the
  abort, which likely needs input events delivered to the window while the dialog is up (the
  report's trackpad). So the test guards that the native Open dialog comes up and the app keeps
  running, not the abort itself. Reproducing the abort would take a mouse event posted through
  AppKit, which needs `unsafe` code and the maintainers' decision.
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
macos_dialog`; the step fails on an abort or a signal), and `release.yml` sets
`BICRAFT_SMOKE_WINDOW=1` on the `cargo xtask dist` step of its two macOS builds. In the gate's own
test run (nextest, or `cargo test`) `macos_dialog` lists one test and prints its note.

GitHub's macOS runners are virtual machines and may have no Metal device. When wgpu cannot
open the window, the app starts again with OpenGL by itself (`--renderer gl`, G133), so the smoke
test's window check also tries OpenGL with no change of its own; `macos_dialog` builds its own
window with wgpu and does not. When no renderer starts, the app ends with eframe's
`WGPU error: …` (and OpenGL's error), and both tests say "no GPU surface on this runner" so it is
not taken for a BIcraft bug. Neither test has run yet (2026-12-16): the
first run is a manual workflow run on the public repository, and what it shows goes here.

## The gate

```text
cargo xtask ci [lint] [test] [webui] [--no-nextest]
```

| Group | Steps |
|---|---|
| `lint` | `cargo fmt --check`, `conflicts`, `layers`, `docs`, `module-docs`, `temp-dirs`, `assets`, `lang`, `profiles`, `cargo clippy --workspace --all-targets --all-features -D warnings`, `fuzz` (`cargo check --manifest-path fuzz/Cargo.toml --all-targets --locked`) |
| `test` | the workspace tests except the heavy ones, then the doctests |
| `webui` | `cargo check` of the browser app for wasm32 (skipped with a note without the target) |

Without a group, all three run, cheap steps first; the run stops at the first failure and prints
each step's duration. `conflicts` fails on a git conflict marker (`<<<<<<<`, a lone `=======` between
markers, `>>>>>>>` at the start of a line) in any file `git ls-files` lists, code included, except
`plan/` and binary files. `module-docs` fails when a non-test module has no `//!` first
line or no valid `//! Role: <verb> <noun> […] [(<qualifier>)]` line (words from
`xtask/vocabulary.toml`, synonyms allowed), unless `xtask/map-undocumented.txt` lists it (the
modules without one when the step came, 2026-12-03); it also fails on an entry that no longer
applies, and on an item's `/// Role:` line with a word outside the vocabulary (it names the
closest allowed word). It reads the source text only (no build). `temp-dirs` fails on a direct call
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

## The nightly path

```text
cargo xtask heavy [--list | --filter-out]
```

`cargo xtask heavy` needs cargo-nextest. It runs:

1. **The heavy tests**, left out of the gate (`xtask/src/heavy.rs`, `HEAVY`). A test goes there
   only when it is a bigger variant of a behaviour that a gate test still covers. One today:
   `tests::speed_ui_tests::a_million_row_report_stays_responsive` (`bicraft-ui`), the UI speed
   scenarios over a 1,000,000-row report, about 20 s; the gate runs the same scenarios over
   100,000 rows (`a_large_report_stays_responsive`, about 5 s). Both run alone under nextest
   (`threads-required = "num-cpus"`); [ui-perf.md](ui-perf.md) has their budgets and numbers.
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
| `bicraft-vertipaq` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=500000` (50000) |
| `bicraft-xpress9` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=100000` (10000 and 8000) |
| `bicraft-auth` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=300000` (30000) |
| `bicraft-bpa` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=60000` (6000) |
| `bicraft-controller` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=100000` (10000) |
| `bicraft-data` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=30000` (1500 to 20000) |
| `bicraft-engine` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=6000` (600 to 3000) |
| `bicraft-locale` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=400000` (40000) |
| `bicraft-render` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=15000` (3000 and 1500) |
| `bicraft-scripts` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=300000` (30000) |
| `bicraft-tsbuild` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=15000` (1500) |
| `bicraft-web` | `fuzz_smoke` | `BICRAFT_FUZZ_SMOKE_ITERS=200000` (20000) |
| `bicraft-engine` | `storage_fuzz::storage_fuzz_matches_the_reference_evaluator`, `aggs_tests::aggregations_fuzz_matches_the_fact` | `BICRAFT_FUZZ_CASES=2400` (240 and 120) |
| `bicraft-engine` | `same_tests` (every fast path, a saved and reopened model, a visual's rows made every way, a continuous axis' points) | `BICRAFT_FUZZ_CASES=2400` (240, 96, 60 and 48) |
| `bicraft-data` | `m::tests_same` (CSV, Parquet, JSON and Excel files read packed and value by value) | `BICRAFT_FUZZ_CASES=6000` (200, and 150 each for the others) |
| `bicraft-engine` | `storage_tests::storage_engine_matches_the_reference_*`, `mem_tests::topn_over_a_grouping_*`, `export_data::tests::an_export_sorted_by_a_value_past_the_grouping_caps_writes_its_first_rows` | `BICRAFT_RANK_PRODUCTS=1000` (300), `BICRAFT_TOPN_ROWS=30000` (10000), `BICRAFT_EXPORT_ROWS=30000` (6000) |
| `bicraft-scan` | `kernel_tests::kernel_matches_a_naive_loop_on_random_shapes` | `BICRAFT_KERNEL_CASES=640` (64) |
| `bicraft-ui` | `speed_ui_tests::random_input_keeps_the_window_responsive` | `BICRAFT_UI_SOAK_ACTIONS=1500` (150) |

`--list` prints both lists; `--filter-out` prints the nextest filter of the gate's tests (every
test but the heavy ones), which the MSRV job uses. A failing long run prints its seed or saves
its input as the gate's run does (docs/fuzzing.md); replay it with the same variables.
The long runs share the gate's build (`--workspace` with a package filter), so after the
gate only the runs themselves take time: about four minutes on Linux (205 s of tests plus a few
seconds per run). The ten
`fuzz_smoke` rows added on 2026-12-23 take about five minutes more, `data` (138 s) and `engine` (72 s) most
of it (measured on 4 cores shared with two fuzzers).

3. **The desktop app's screenshot tests** (`gpu-tests`, gap G202 in
   [history/gaps-done.md](history/gaps-done.md)): about 130 tests of `bicraft-desktop` that draw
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

`apps/bicraft-cli/tests/browser_control.rs` runs the browser app in a real headless browser, with no
display, GPU, driver or Node: `bicraft-cli view` and `bicraft-cli serve` driven through the UI control
channel, and a report framed by a page of another origin that renews its token
([embedding.md](embedding.md#renewal-in-the-frame)). The tests of `browser_control/embedding.rs` try an
embedded report whole, from the guide's own page (Chromium only: they read the frame and press keys
through its DevTools protocol). All are ignored by default, because they need
a `bicraft-cli` built with the app embedded and a browser:

```sh
cargo install wasm-bindgen-cli --version <the one in Cargo.lock> --locked --root "$TOOLS"
BICRAFT_WEBUI_TOOLS="$TOOLS" cargo xtask webui              # <target>/webui
export BICRAFT_WEBUI_DIR="$PWD/target/webui"                # embedded at build time (absolute)
export BICRAFT_CHROMIUM=/usr/bin/google-chrome              # or BICRAFT_FIREFOX=/usr/bin/firefox
export BICRAFT_BROWSER_REQUIRED=1                           # a missing part fails, never skips
cargo test -p bicraft-cli --test browser_control -- --ignored --test-threads 1
```

Three more press real keys and read the page's elements through Chromium's DevTools
(`apps/bicraft-cli/tests/devtools/mod.rs`, on a loopback port the browser chooses), so they need `BICRAFT_CHROMIUM`:
Shift+F10 opens a visual's menu twenty times out of twenty, the page's live region says what the focus reached, and the
full app's panes are headings, lists and buttons ([webui.md](webui.md#screen-readers)).

Chromium draws WebGL on the CPU (`--use-angle=swiftshader`) and runs without its sandbox, which a
container does not allow. `BICRAFT_BROWSER_SHOTS=<DIR>` keeps the screenshots. Measured on 2026-12-23
on 4 cores (Linux): the bundle 8 min, `bicraft-cli` with it 5 min, the three tests 14 s in Chromium 159; the seven of the embedding 3 min, half of it one token's life.

No workflow runs them yet: the bundle is a release build of the app, which the `webui` job's check
does not make, so a job of its own, after `webui` and on pushes to main or nightly, suits them better
than the gate. GitHub's `ubuntu-latest` image has both browsers.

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
| test (ubuntu-latest, windows-latest) | `cargo xtask ci test` (nextest), JUnit report uploaded |
| webui | `cargo xtask ci webui` with the wasm32 target |
| msrv | the gate's tests and the doctests on the `rust-version` of the root `Cargo.toml` (1.95), whole workspace |
| deny | `cargo deny --all-features --locked check` over `deny.toml` (prebuilt cargo-deny from `taiki-e/install-action`, no Rust build) |

`.github/workflows/plan-check.yml`, on the same events, runs `cargo xtask plan-check` in a job of
its own (below), so a planning-docs failure shows as its own check, apart from the code jobs.

- **Toolchain.** The lint, test and webui jobs use the toolchain pinned in `RUST_TOOLCHAIN`. A
  new Rust release therefore does not empty the caches; bump it deliberately (the nightly
  latest-stable job shows what a bump brings).
- **Caches** (`Swatinem/rust-cache`, compiled dependencies). One entry per job and OS, keyed on
  the toolchain, `Cargo.lock`, the member manifests, the `CARGO_*` environment and a hash of the
  root `Cargo.toml`'s `[profile.*]` sections, those of BIcraft's own crates left out (the cache
  holds none of them). Only pushes to main save; pull requests restore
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
  row unless its heading says `— done` or `— fixed`, and no open gap also has an entry in
  `docs/history/gaps-done.md` unless a heading says `reopened`;
- every relative link and `#anchor` of the tracked Markdown resolves to a tracked file or folder
  and to a heading of the target (GitHub's slugs: lower case, punctuation dropped, spaces to
  `-`, `-1`, `-2` for duplicates) or an HTML `id`; each broken one is listed as `file:line`;
- the "Open gaps" row of ROADMAP.md's headline, between `<!-- OPEN-GAPS -->` markers, holds the
  table's count by priority (`--write` rewrites it; the default only checks), and the ranked
  table of `gaps.md` has as many rows as its "top N" heading and as many "yes" rows as its text says;
- when `docs/gaps.md` differs from the merge base with `main` (or with `--base REF`),
  `docs/history/roadmap-log.md` has a new top line dated today (UTC) or later, or no earlier
  than the last commit's day when the check reruns on an older commit.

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
- **What is left** is the size of the crates: `bicraft-engine`'s generated code (5.9 million lines of LLVM IR) is
  spread over 150,000 functions, the largest group (`Vec` built from iterators) 3 % of it.

| Test (in the gate's run, other tests beside it) | Before | After |
|---|---|---|
| `an_export_sorted_by_a_value_past_the_grouping_caps_writes_its_first_rows` | 146 s | 30 s |
| `topn_over_a_grouping_under_small_caps_gives_the_same_rows` | 69 s | 7 s |
| `topn_over_a_grouping_by_ranges_gives_the_same_rows` | 68 s | 9 s |
| `storage_engine_matches_the_reference_evaluator` | 66 s | 6 s (alone) |
| `storage_engine_matches_the_reference_on_dirty_data` | 65 s | 6 s (alone) |
| `storage_engine_matches_the_reference_on_sorted_runs` | 65 s | 6 s (alone) |
| `every_command_survives_empty_and_hostile_params` (four threads) | 70 s | unchanged (54 to 78 s) |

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

### Where engine tests go

`crates/engine/tests/` holds the engine's integration tests. A new engine test goes there when
it drives the engine only through its public API (`Session::execute`, the public fields of
`Session`, `COMMANDS`, the re-exported types), in the binary of its area:

| Binary | Area |
|---|---|
| `tests/model/` | model edits, history, import, model readers and properties, partitions, perspectives, translations, Power Query, data sources, storage statistics, DAX queries |
| `tests/report/` | report commands, checks and repairs, bound values, usage, themes, interactions, filters, the snapshot |
| `tests/files/` | saving, converting, diffing, new packages, the PBIP data cache, opening in Desktop, auto-recovery |
| `tests/commands/` | the command table, its UI placement, the server-mode roles |
| `tests/<name>.rs` | a test that needs a process of its own (`hostile_params.rs` installs a panic hook) or local data (`real_reports.rs`) |

Each binary's `main.rs` mounts the files under the module path they had inside the crate
(`#[path = "."] mod snapshot { #[path = "snapshot_tests.rs"] mod tests; }`; the `#[path = "."]`
keeps the files next to `main.rs`, as a path through a missing directory does not resolve on
Linux), so a test keeps its name when it moves, and the nextest filters (`.config/nextest.toml`,
`xtask/src/heavy.rs`) match by name within `package(bicraft-engine)` whatever the binary. Add a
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
