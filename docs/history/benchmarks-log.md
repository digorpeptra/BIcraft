> The record of BIcraft's measures from October to December 2026, for developers, in the order they were written, and no longer kept up to date: sections before 2026-12-30 may time the engine of before 0.16.0. What BIcraft takes today is in [benchmarks.md](../benchmarks.md), how to run the benches in [benches.md](../dev/benches.md).

# Benchmarks

> **These figures are old.** They were measured between October and December 2026, most of them before version 0.16
> and its new engine, and each keeps its date. They are kept as a record for developers. For BIcraft today beside
> DataFusion, DuckDB and Polars, read [the comparison](../comparison/README.md).

`cargo xtask bench` measures BIcraft on synthetic models, reports and packages. It can also run
on the local real sample. Each case is measured in two ways:

- **in-process**: the crates are called directly, the way the engine calls them
- **end to end**: through the release `bicraft-cli` binary, process start included (until
  [G431](gaps-done.md#g431-the-benches-look-for-the-command-line-under-the-desktop-apps-name-2026-12-23-closed-2026-12-31) is closed, copy it
  to `target/release/bicraft` and pass `--no-build`)

The harness lives in `xtask/src/bench.rs`, the cases in `xtask/src/bench/inproc.rs`, and the
generators in `xtask/src/bench/synth.rs` and `xtask/src/bench/vertipaq.rs`.

`cargo xtask engine-bench` measures BIcraft's DAX evaluator on a star schema from 10 k to 100 M
fact rows and checks its answers against reference results: see
[the DAX engine bench](#the-dax-engine-bench). Two variants add a dimension of millions of rows
and skewed data: [big dimension and skewed data](#big-dimension-and-skewed-data-2026-10-26).
`cargo xtask engine-bench unseen` asks the same kinds of questions of seventeen unlike models drawn from
a seed: [data nobody tuned for](#data-nobody-tuned-for-2026-12-23).
`cargo xtask bench recent` times the Navigator, refresh per source, the Power Query editor,
DirectQuery, export and the app's start, with a budget per case: see
[recent features](#recent-features-2026-12-02).

```text
cargo xtask bench [--quick] [--real] [--real-file PATH] [--filter TEXT] [--json PATH]
                  [--no-build] [--cli-only] [--keep]
```

| Option | Effect |
|---|---|
| `--quick` | Smaller sizes and a quarter of the runs. Skips the 10,000-measure, 1,000-table, 100-page and 64 MB cases. About 1–1.5 minutes of measuring on the machine below; under 2 minutes in total once the release builds are cached. |
| `--real` | Adds the local-only sample `$BICRAFT_TESTDATA/sample1/report.pbix`; `--real-file` points at another file. Only timings and counts are printed. Nothing from the file is written anywhere. |
| `--filter TEXT` | Runs only the cases whose group or name contains `TEXT` (case-insensitive). |
| `--json PATH` | Also writes the raw results (median, p95 and min seconds, items, bytes). |
| `--no-build` | Uses the existing `target/release/bicraft-cli`. Without it, the bench first runs `cargo build --release -p bicraft-cli`. |
| `--cli-only` | Runs only the end-to-end cases (CLI and MCP). |
| `--keep` | Keeps the generated inputs (under the OS temp dir), for profiling a case by hand. |

## Method

- **Builds.**
  - `cargo xtask bench` re-runs xtask as
    `cargo run --release -p xtask --features bench -- bench …`.
  - The in-process cases need the workspace crates, which xtask links only with the `bench`
    feature. Without the feature, the other xtask commands do not have to build the whole
    workspace.
  - Both binaries use the workspace release profile: thin LTO, `codegen-units = 1`, stripped.
- **Harness.**
  - Each case runs once untimed as a warm-up. A case that takes 0.5 s or more keeps its warm-up
    as a sample.
  - Then up to N timed runs, within a budget of 20 s per case (4 s with `--quick`).
  - The harness reports the median, the p95 (nearest rank) and the throughput.
  - Inputs that a case modifies, such as project copies, are prepared outside the timed part.
- **Inputs.** Every input is generated with a fixed seed into `<temp>/bicraft-bench-<pid>`, which
  is deleted at the end.

  | Input | Shape |
  |---|---|
  | Models (TMSL `model.bim`) | `N` tables × 20 typed columns × 10 measures, M partitions, a chain of relationships |
  | Measure DAX | A mix of `SUM`, `CALCULATE`/`FILTER`/`ALL`, `SUMX`, `VAR`/`DIVIDE`, `DISTINCTCOUNT`, `IF`, `REMOVEFILTERS`/`KEEPFILTERS`, `SWITCH` |
  | Measure references (`model.validate` cases) | Each measure references the previous one in chains of 100, plus two 3-measure cycles |
  | Reports | Built with `page.add`/`visual.add`: 20 visuals per page across 5 visual types, bound to columns, measures and aggregations |
  | PBIX | The `synthetic` module of `crates/pbix` around the metadata fixture, optionally with 1,000 extra measures and 8 or 32 MB of storage padding |
  | XPress9 input | ABF-like bytes: UTF-16 XML, packed small integers, repeated strings, 25% noise |
  | VertiPaq columns | Hybrid RLE + bit-packed segments of 1,048,576 rows, 1,000 distinct values |
- **Variance.** Other agents built the workspace and Power BI Desktop was running while these
  numbers were taken. Absolute numbers vary by up to 2–4× between runs on Windows (for example,
  XPress9 compression of 1 MB took 54 ms, 71 ms and 223 ms in three runs). Compare cases within
  one run, and re-run a case with `--filter` before drawing conclusions from a single number.

## Machine

| | |
|---|---|
| CPU | AMD Ryzen AI 9 365 w/ Radeon 880M (20 threads) |
| Windows | Windows 11, 10.0.26200; inputs on NTFS under `%TEMP%`; Defender on |
| WSL | Linux 6.18.54.1-microsoft-standard-WSL2 (Ubuntu); inputs on ext4 under `/tmp` |
| rustc | 1.99.0 (b940084d7 2026-09-28) |
| Date | 2026-10-13 |

## Headline numbers

The two columns are full runs (`cargo xtask bench --real`). The complete tables are at the end.

| What | Windows | WSL |
|---|---:|---:|
| Process start (`bicraft-cli --version`) | 28.6 ms | 2.3 ms |
| `dax.validate`, one expression, no model | 7.0 µs | 2.9 µs |
| `dax.validate`, one expression, 1,000-measure model | 23 µs | 11 µs |
| `dax.validate`, 10,000 expressions, 1,000-measure model | 1.16 s | 0.62 s |
| `model.validate`, 100 / 1,000 / 10,000 measures (after the G5 fix) | 11 ms / 33 ms / 0.22 s | 9 ms / 35 ms / 0.20 s |
| TMSL read, 1,000 tables (5.4 MB) | 144 ms | 76 ms |
| TMDL read from folder, 1,000 tables | 442 ms | 173 ms |
| PBIR read, 100 pages × 20 visuals (2,105 files) | 275 ms | 71 ms |
| `report.validate` with model cross-checks, 100 pages | 250 ms | 162 ms |
| `project.new` end to end (CLI, 100 tables) | 188 ms | 46 ms |
| Edit loop ×100 (`measure.add` → `file.save` → `report.validate`), one `bicraft-cli run` | 4.7 s | 2.2 s |
| The same as 100 separate `bicraft-cli run` processes | 10.2 s | 3.8 s |
| MCP: 100 `validate_dax` calls over one stdio session, process included | 25 ms | 5.6 ms |
| XPress9 decompress (64 MB; after hot spot 5, was 102 / 180 MB/s; harness, best of 5) | 1,217 MB/s | 908 MB/s |
| XPress9 compress, 1 / 16 / 64 MB (after the G6 fix; was 4.7–20 / 3.2–6.7 / 3.9–5.5 and 20 / 6.7 / 4.4 MB/s) | 70 / 295 / 200 MB/s | 56 / 178 / 235 MB/s |
| PBIX `write_model` (+1 measure), 32 MB of storage (after the G6 fix; was 11.0 s and 8.0 s) | 0.88 s | 0.75 s |
| SQLite: write / scan, 200,000 rows | 0.41 M / 2.0 M rows/s | 0.95 M / 3.6 M rows/s |
| VertiPaq decode, 8 M rows: data ids / value-encoded / hash-encoded cells | 200 / 53 / 63 M cells/s | 705 / 46 / 47 M cells/s |
| Real sample (local only): `read_model` / `read_report` / `write_model` | 14 / 13 / 65 ms | 5 / 4 / 32 ms |

Windows and WSL compared:

- **Windows overhead.** On Windows, the end-to-end cases and the cases that touch many small
  files are 3–10× slower than on WSL. The causes are process start (about 25 ms against 2–3 ms),
  NTFS, and on-access scanning:

  | Case | Windows | WSL |
  |---|---:|---:|
  | `pbir::write_dir`, 100 pages | 525 ms | 78 ms |
  | `tmdl::write_folder`, 1,000 tables | 589 ms | 95 ms |

  Pure compute is closer: DAX, TMSL and XPress9 are 1.2–2× slower on Windows. VertiPaq value
  decoding is about even.
- **Freshly copied projects on Windows.** The MCP case on a freshly copied 10-page project took
  614 ms on Windows against 28 ms on WSL. Opening a project that was not just copied took 140 ms,
  and 50 `add_measure` calls added almost nothing. The first open of new files on Windows
  appears to pay for scanning.
- **Real sample on WSL.** The CLI cases on the real sample are slower on WSL than on Windows. The
  sample is read from `/mnt/c` through the 9p bridge.
- **Batching amortizes process start.** One `bicraft-cli run` batch (or one MCP session) is about
  2× faster than 100 separate processes on both systems. It is also the only way to amortize the
  25 ms process start on Windows.

## Hot spots (what to optimize first)

The three slowest areas were profiled on WSL with `perf record -e cpu-clock` on the release
binary, built with `CARGO_PROFILE_RELEASE_STRIP=false CARGO_PROFILE_RELEASE_DEBUG=line-tables-only`.
Samples were symbolized with `addr2line`, because this `perf` build cannot resolve Rust symbols
itself. There is no sampling profiler on the Windows side.

1. **`model.validate` grew quadratically with the number of measures** ([gaps](../gaps.md) G5).
   Fixed on 2026-10-13.

   | Measures | Before (Windows / WSL) | After (Windows / WSL) |
   |---|---:|---:|
   | 100 | 13 ms / 11 ms | 11 ms / 9 ms |
   | 1,000 | 0.20 s / 0.16 s | 33 ms / 35 ms |
   | 10,000 | 12.7 s / 10.8 s | 0.22 s / 0.20 s |

   84% of the samples were in `SemanticModel::measure`, a linear case-insensitive scan of every
   table's measures, which the binder and the type checker called for every measure reference.
   The type checker also re-inferred referenced measures through their chains for every object,
   because its memo lived for one expression. `model.validate` now uses one
   `bicraft_dax::Validator` per pass: a name index built once (`ModelIndex`) and a cache of the
   exact types of measures and calculated columns. What remains at 1,000 measures is mostly the
   two cycles: the ~200 measures that depend on them are still inferred per expression, 16
   measures deep each. The CLI `validate-model` on 10,000 measures went from 11 s to 0.3 s.
2. **Saving a PBIX re-compressed the whole `DataModel` at 4–20 MB/s** (G6). Fixed on
   2026-10-14.
   - `write_model` after adding one measure to a PBIX with 32 MB of storage took 8–11 s; it now
     takes 0.75–0.9 s (10–12×). Most of what remains is decompression (the read, and the
     check that the new part decodes to the written backup), at 100–190 MB/s.
   - The profile: about 66% of the samples were in `Encoder::lookup`, the LZ77 match finder,
     and within it ~60% on the loads of the hash-chain walk. The cost per byte grew with the
     input because the match finder's tables (a 2^21-entry hash table, 4 M chain links and the
     4 MiB window, about 28 MB) stop fitting in the caches once the input passes about 1 MB;
     the search itself is bounded. The exact encoder cannot walk differently without changing
     its output, so it only got cheaper match extension (8 bytes at a time) and word-sized
     slice reads, which are within the noise on this loaded machine.
   - The fix is `bicraft_xpress9::CompressionMode` (`docs/formats/xpress9.md` §6). The
     default, `Fast`, compresses each 2 MiB chunk with its own encoder, primed with the
     256 KiB that precede the chunk, on up to 8 threads, with a lookup depth of 1 (upstream's
     2^12-entry hash table); the blocks are renumbered into one session. `Balanced` is the same
     with Desktop's match search; `Exact` is the old single-encoder path (Desktop's bytes).
     Output is identical for every thread count and on Windows and Linux. Desktop 2.158 opens
     files written in every mode.

   Measured with a release harness that calls `compress_with_plan`, the old build and each
   mode run alternately on the same input (the bench's synthetic ABF-like bytes; best of 2–3
   runs; MB/s of input; the machine was loaded by parallel builds, so single runs vary 2×):

   | Input | Before (Windows / WSL) | `Exact` | `Balanced` | `Fast` (default) |
   |---|---:|---:|---:|---:|
   | 1 MB (one chunk) | 22 / 20 | 28 / 25 | 20 / 24 | 51 / 58 |
   | 16 MB | 7.4 / 9.5 | 11 / 5.6 | 44 / 34 | 288 / 146 |
   | 32 MB | 3.9 / 5.8 | 2.9 / 5.8 | 35 / 26 | 293 / 249 |
   | 64 MB | 2.8 / 4.7 | 2.9 / 5.4 | 33 / 23 | 222 / 217 |
   | 192 MB (round trip checked) | | | 36 / 49 | 345 / 281 |

   | Output size | `Exact` | `Balanced` | `Fast` |
   |---|---:|---:|---:|
   | 32 MB synthetic | 16,536 KB | 16,519 KB | 16,948 KB (+2.5%) |
   | Real sample ABF (local only, 0.94 MB) | 127 KB | 127 KB | 132 KB (+4%) |

3. **PBIR schema validation re-parsed the vendored schemas on every call** (G11). Fixed on
   2026-10-14.
   - In the edit-loop profile (300 commands in one `bicraft-cli run`), the top frames were
     `serde_json` map building and SipHash under `pbir::schema` and `pbir::validate`, then the
     PBIR and TMDL writers.
   - `validate_documents` built a new `Store` and parsed the schemas again for each call. The
     bigger cost was per document: every schema node visited looked its keywords up by name in
     the raw `serde_json` map, and every property visited built a JSON-pointer string.
   - Now each vendored schema is compiled once per process into a node arena (`$ref`s resolved to
     ids, properties sorted, patterns compiled, messages and pointers built only for issues) and
     cached per root file; parsed files are shared between roots (`docs/formats/pbir.md`
     §Validation).

   Measured with a release harness that calls `bicraft_pbir::validate_documents` directly, the
   old and new builds run alternately on the same machine (Windows, under load from parallel
   builds; median of 100 runs, 3 rounds, range of the medians):

   | Input | Before | After |
   |---|---:|---:|
   | Real sample (local only, 137 documents) | 22–38 ms | 10–13 ms |
   | Committed fixture, 2 pages (17 documents) | 2.6–5.3 ms | 0.6–0.7 ms |
   | Fixture page cloned, 11 pages (89 documents) | 13–17 ms | 2.8–3.3 ms |
   | Fixture page cloned, 101 pages (809 documents) | 108–120 ms | 37–40 ms |
   | Bench report (`cargo xtask bench --keep`), 1 page × 20 visuals (24 documents) | 3.0–3.2 ms | 0.8–1.0 ms |
   | Bench report, 10 pages (213 documents) | 13–19 ms | 6.7–7.5 ms |
   | Bench report, 100 pages (2,103 documents) | 131–157 ms | 80–88 ms |
   | First call in a process (compiles the schemas), 2 pages | 3.4–7.1 ms | 4.4–6.5 ms |

   The first call costs about 1–2 ms more than before (compiling is dearer than parsing); every
   later call in the process is 1.6–8× faster. The bench's visuals carry more query and
   formatting JSON per file than the fixture, so the per-file share (JSON parsing, `anyOf` fan-out
   over the `semanticQuery` expression kinds) is larger there. The full-results tables below are
   from before the fix; a rerun of `cargo xtask bench --filter Reports` on the loaded machine gave
   `pbir::validate_documents` 2.2 / 14.1 / 133 ms for 1 / 10 / 100 pages.

4. **Windows process start and small-file I/O** ([gaps](../gaps.md) G23). Worked on 2026-10-14.

   - **Process start is the operating system's floor, not ours.** `bicraft-cli --version` (18 MB
     release binary) starts as fast as a 160 KB Rust hello-world on the same machine: medians of
     19–30 ms for both over three runs of 200 starts, alternating, with or without the 64 MiB
     worker thread (`whoami.exe`: 27 ms). `bicraft-cli` has no static initializers; the schemas and
     catalogs are already built lazily on first use. On WSL both start in 1–3 ms. The only remedy
     is not starting processes: one `bicraft-cli run` batch or an MCP session (see above).
   - **Small files: overlap the opens.** On Windows each file open and folder listing costs far
     more than the bytes (on-access scanning, NTFS), and a PBIR report keeps every visual in a
     folder of its own: the 100-page bench report is 2,105 files in 2,200 folders. Measured on
     that layout, listing the folders took ~100–140 ms and reading the files ~120 ms, one thread;
     with 8–16 threads, 20–40 ms and 20–25 ms. Changes:
     - `crates/pbir/src/fs.rs`: the report is read one folder level at a time, the folders of a
       level by up to 16 threads (each lists its folders and reads their files); documents are
       compared and written by up to 16 threads.
     - `crates/tmdl`: files are read with one open each (sizes come from the folder listing,
       not a second `metadata` open) on up to 16 threads, and parsed on several threads; files
       are compared and written on up to 16 threads; stale files are found by name, and
       `canonicalize` (an open per call) is only used for names that differ in case alone,
       instead of twice per file.
     - Fewer than 16 items run on the calling thread; a thread that cannot be started runs its
       share on the calling thread.

   Before / after, same machine and session, release builds of the tree before and after the
   change (median of 7 in-process runs, or 15 CLI runs; 100-page bench report, 1,000-table
   model):

   | Case | Windows before | Windows after | WSL before | WSL after |
   |---|---:|---:|---:|---:|
   | `bicraft-cli --version` | 24–30 ms | 20–30 ms (= hello-world) | 7.4 ms* | 7.5 ms* |
   | CLI `validate-report`, 100 pages | 608–775 ms | 377–534 ms | 378–400 ms | 317–319 ms |
   | `pbir::read_dir`, 100 pages | 619–624 ms | 152–161 ms | 74–89 ms | 50–53 ms |
   | `pbir::write_dir`, 100 pages, new folder | 2.74–2.86 s | 1.31–1.47 s | 87–91 ms | 39 ms |
   | `tmdl::write_folder`, 1,000 tables, new folder | 2.02–2.47 s | 1.35–1.88 s | 94–101 ms | 102–110 ms |
   | `tmdl::write_folder`, 1,000 tables, unchanged | 486–513 ms | 156–168 ms | 76 ms | 59–60 ms |
   | `tmdl::read_folder`, 1,000 tables | 404–424 ms | 239–296 ms | 107–136 ms | 99–110 ms |

   \* timed from a bash loop that also starts `date`; the bench's 2.3 ms is the cleaner figure.

   What remains of `validate-report` is compute (JSON parsing, schema validation, model checks),
   about the same on both systems. Creating many new files stays slow on Windows (new files are
   scanned on close): writing a 2,105-file report into an empty folder still takes over a second.
   The machine was shared with other builds during these runs; the full-results tables below are
   from before the change.

5. **Reads and saves were bound by XPress9 decompression at 100–190 MB/s.** Worked on
   2026-10-14. After G6, a PBIX save spent most of its time decoding: the read, then the check
   that the new part decodes to the written backup.
   - The profile (WSL `perf`, single-threaded decode) put the time in the per-symbol work of
     the ported streaming decoder: a bit-reader load per peek, closure-wrapped table walks, a
     `Vec::push` per literal, and a copy of every decoded slice out of the shifting history
     buffer.
   - Changes (`docs/formats/xpress9.md` §7):
     - **A fast decoder** decodes whole blocks in place. It uses a 64-bit bit buffer, a
       4,096-entry table that yields one or two literals per lookup, and 16-/8-byte match
       copies. Bounds checks go through safe slice access.
     - **Parallel decode on up to 8 threads.** Blocks depend on each other only through the
       history. A block whose history is not decoded yet records the matches that need it, and
       the calling thread replays them in order afterwards.
     - **A parallel `verify_datamodel`** replaces decompress-and-compare on the save path. Each
       block is decoded against the expected backup as its history and compared as it comes,
       without building the output.
     - **The ported decoder stays as the reference.** On any failure the decoder falls back to
       it, so bytes and errors are unchanged (asserted by the fuzz smoke tests).
     - **An unchanged backup keeps the original part.** `write_data_model` returns the original
       part when the re-packed backup is byte-identical, with no compression and no check.
   - Output was byte-identical to the old decoder on every local sample:
     - all PBIX `DataModel` parts and `cache.abf` files;
     - a 113 MB single-threaded part;
     - multithreaded parts of 578 MB and 845 MB (10 sessions each).

   Measured with a release harness that links the old crate and the new one and runs them
   alternately on the same input (best of 5, median in parentheses; MB/s of decoded output; the
   machine was loaded by other agents' builds):

   | Input | Old (Windows / WSL) | New, 1 thread | New, up to 8 threads |
   |---|---:|---:|---:|
   | Synthetic 64 MB, `Fast` part (32 chunks) | 157 (133) / 183 (164) | 383 (256) / 325 (293) | 1217 (952) / 908 (798) |
   | Synthetic 16 MB, `Exact` part (Desktop's encoding, 8 chunks) | 107 (106) / 180 (172) | 190 (187) / 285 (273) | 456 (412) / 865 (657) |
   | Real sample (local only, 0.97 MB, one block) | 648 (573) / 640 (509) | 904 (865) / 760 (641) | same path (one block) |
   | Multithreaded 578 MB part (local only, 10 sessions, session by session) | 171 / 182 | | 856 / 592 |

   | Save-path step | Old (Windows / WSL) | New |
   |---|---:|---:|
   | Verify a 64 MB part (decompress + compare → `verify_datamodel`) | 434 ms / 428 ms | 30 ms / 31 ms |
   | Compress (`Fast`) + verify, 32 MB | 258 ms / 305 ms | 109 ms / 136 ms |

   A one-block part cannot be split, so a small real sample gains only from the single-thread
   loop (1.2–1.4×). Desktop's `Exact` streams reach back up to 4 MiB, so about 40% of the <!-- perf-guard: ok (BIcraft before and after) -->
   matches in a 2 MiB block are replayed sequentially. That is why the 16 MB `Exact` case scales
   less than the `Fast` one.

Next in line are smaller items:

- `tmdl::read_documents` at 10–30 MB/s, about 3× slower than the TMSL reader on the same model.
- VertiPaq value conversion at about 50 M cells/s, against 200–700 M data ids/s. The time goes
  into building a `Vec<CellValue>` of 8 M enums.

## Full results

Full runs on 2026-10-13: Windows 394 s, WSL 309 s, 95 cases each, no failures. Throughput is
items/s and/or MB/s of input. A notes column records sanity facts such as the invalid measures
(the 6 cycle members) and the issues found. The `model.validate` and `validate-model` rows were
re-measured after the G5 fix with `cargo xtask bench --filter validate`; the full-run numbers
before the fix are in the hot spots above.

### DAX validation

| Case | Windows median (p95) | WSL median (p95) | Throughput (Windows / WSL) | Notes |
|---|---:|---:|---|---|
| dax.validate, 1 expression, no model | 7.0 µs (10.0 µs) | 2.9 µs (4.4 µs) | 142.9 kexpr/s / 346.6 kexpr/s | valid=true |
| dax.validate, 1 expression, model 100 tables / 1,000 measures | 23.4 µs (48.0 µs) | 10.9 µs (31.5 µs) | 42.7 kexpr/s / 92.2 kexpr/s | valid=true |
| dax.validate, 10,000 expressions, same model | 1.16 s (2.52 s) | 624.0 ms (722.4 ms) | 8.6 kexpr/s, 0.7 MB/s / 16.0 kexpr/s, 1.3 MB/s | invalid=625 |
| model.validate, 100 measures (chains of 100, 2 cycles) | 11.4 ms (16.4 ms) | 9.4 ms (12.3 ms) | 8.8 kmeasure/s / 10.6 kmeasure/s | invalid=6, cycles=2 |
| model.validate, 1000 measures (chains of 100, 2 cycles) | 32.6 ms (49.0 ms) | 35.2 ms (42.6 ms) | 30.7 kmeasure/s / 28.4 kmeasure/s | invalid=6, cycles=2 |
| model.validate, 10000 measures (chains of 100, 2 cycles) | 216.0 ms (275.2 ms) | 196.6 ms (230.9 ms) | 46.3 kmeasure/s / 50.9 kmeasure/s | invalid=6, cycles=2 |

### Model files (TMSL / TMDL), tables × 20 columns × 10 measures

| Case | Windows median (p95) | WSL median (p95) | Throughput (Windows / WSL) | Notes |
|---|---:|---:|---|---|
| tmsl::read, 10 tables | 966.7 µs (1.4 ms) | 556.4 µs (736.2 µs) | 10.3 ktable/s, 57 MB/s / 18.0 ktable/s, 99 MB/s | 53 KB TMSL |
| tmsl::write, 10 tables | 712.4 µs (818.5 µs) | 484.8 µs (1.8 ms) | 14.0 ktable/s, 122 MB/s / 20.6 ktable/s, 179 MB/s |  |
| tmdl::write_documents, 10 tables | 1.3 ms (1.3 ms) | 737.2 µs (1.3 ms) | 10.3 kfile/s, 42 MB/s / 17.6 kfile/s, 73 MB/s |  |
| tmdl::read_documents, 10 tables | 2.4 ms (3.0 ms) | 1.4 ms (1.6 ms) | 41.8 kmeasure/s, 22 MB/s / 74.0 kmeasure/s, 40 MB/s |  |
| tmdl::write_folder (disk), 10 tables | 5.0 ms (6.5 ms) | 1.0 ms (1.3 ms) | 2.6 kfile/s, 11 MB/s / 13.0 kfile/s, 54 MB/s |  |
| tmdl::read_folder (disk), 10 tables | 4.3 ms (4.9 ms) | 1.7 ms (2.6 ms) | 2.3 ktable/s, 13 MB/s / 5.7 ktable/s, 31 MB/s |  |
| tmsl::read, 100 tables | 14.9 ms (16.7 ms) | 6.0 ms (8.0 ms) | 6.7 ktable/s, 37 MB/s / 16.7 ktable/s, 93 MB/s | 540 KB TMSL |
| tmsl::write, 100 tables | 10.9 ms (13.0 ms) | 3.4 ms (4.4 ms) | 9.2 ktable/s, 80 MB/s / 29.0 ktable/s, 253 MB/s |  |
| tmdl::write_documents, 100 tables | 12.1 ms (14.1 ms) | 6.1 ms (6.9 ms) | 8.5 kfile/s, 45 MB/s / 16.9 kfile/s, 89 MB/s |  |
| tmdl::read_documents, 100 tables | 30.8 ms (45.6 ms) | 14.7 ms (17.3 ms) | 32.4 kmeasure/s, 18 MB/s / 67.9 kmeasure/s, 37 MB/s |  |
| tmdl::write_folder (disk), 100 tables | 41.0 ms (47.5 ms) | 10.1 ms (11.6 ms) | 2.5 kfile/s, 13 MB/s / 10.2 kfile/s, 54 MB/s |  |
| tmdl::read_folder (disk), 100 tables | 40.1 ms (51.0 ms) | 16.9 ms (25.3 ms) | 2.5 ktable/s, 13 MB/s / 5.9 ktable/s, 32 MB/s |  |
| tmsl::read, 1000 tables | 143.9 ms (169.3 ms) | 76.4 ms (87.6 ms) | 6.9 ktable/s, 39 MB/s / 13.1 ktable/s, 73 MB/s | 5450 KB TMSL |
| tmsl::write, 1000 tables | 88.8 ms (96.2 ms) | 61.0 ms (69.9 ms) | 11.3 ktable/s, 99 MB/s / 16.4 ktable/s, 143 MB/s |  |
| tmdl::write_documents, 1000 tables | 101.0 ms (108.5 ms) | 66.7 ms (71.4 ms) | 9.9 kfile/s, 54 MB/s / 15.0 kfile/s, 82 MB/s |  |
| tmdl::read_documents, 1000 tables | 516.9 ms (639.2 ms) | 171.2 ms (189.0 ms) | 19.3 kmeasure/s, 11 MB/s / 58.4 kmeasure/s, 32 MB/s |  |
| tmdl::write_folder (disk), 1000 tables | 588.5 ms (3.63 s) | 94.6 ms (104.1 ms) | 1.7 kfile/s, 9.3 MB/s / 10.6 kfile/s, 58 MB/s |  |
| tmdl::read_folder (disk), 1000 tables | 442.4 ms (491.3 ms) | 172.6 ms (176.9 ms) | 2.3 ktable/s, 12 MB/s / 5.8 ktable/s, 32 MB/s |  |

### Reports (PBIR), pages × 20 visuals, model 10 tables / 100 measures

| Case | Windows median (p95) | WSL median (p95) | Throughput (Windows / WSL) | Notes |
|---|---:|---:|---|---|
| build via page.add/visual.add commands, 1 pages | 2.0 ms (2.8 ms) | 747.8 µs (1.2 ms) | 12.1 kcmd/s / 32.1 kcmd/s |  |
| pbir::read_dir, 1 pages | 4.7 ms (6.7 ms) | 579.3 µs (736.3 µs) | 4.3 kvisual/s, 5.6 MB/s / 34.5 kvisual/s, 45 MB/s | 26 files, 25 KB |
| pbir::write_documents, 1 pages | 310.2 µs (417.6 µs) | 135.1 µs (161.9 µs) | 77.4 kfile/s, 84 MB/s / 177.6 kfile/s, 194 MB/s |  |
| pbir::write_dir (disk), 1 pages | 9.0 ms (11.6 ms) | 684.5 µs (798.2 µs) | 2.2 kvisual/s, 2.9 MB/s / 29.2 kvisual/s, 38 MB/s |  |
| pbir::validate_documents (schemas), 1 pages | 4.9 ms (5.9 ms) | 2.0 ms (2.7 ms) | 5.3 kfile/s, 5.3 MB/s / 12.8 kfile/s, 13 MB/s | issues=0 |
| report.validate (schemas + model fields), 1 pages | 7.2 ms (8.7 ms) | 3.1 ms (3.9 ms) | 2.8 kvisual/s / 6.4 kvisual/s | errors=0 |
| file.open (PBIP: TMDL + PBIR), 1 pages | 10.5 ms (12.9 ms) | 2.2 ms (2.9 ms) | 1.9 kvisual/s / 8.9 kvisual/s |  |
| file.save after a visual move (PBIR rewrite), 1 pages | 16.6 ms (21.2 ms) | 2.5 ms (3.2 ms) | 1.2 kvisual/s / 8.0 kvisual/s |  |
| CLI validate-report, 1 pages | 43.2 ms (48.7 ms) | 12.4 ms (13.8 ms) | 463 visual/s / 1.6 kvisual/s |  |
| build via page.add/visual.add commands, 10 pages | 2.9 ms (3.7 ms) | 2.7 ms (3.6 ms) | 74.3 kcmd/s / 79.0 kcmd/s |  |
| pbir::read_dir, 10 pages | 29.6 ms (37.7 ms) | 7.5 ms (14.3 ms) | 6.7 kvisual/s, 8.4 MB/s / 26.6 kvisual/s, 33 MB/s | 215 files, 244 KB |
| pbir::write_documents, 10 pages | 2.3 ms (3.8 ms) | 1.9 ms (2.1 ms) | 93.5 kfile/s, 110 MB/s / 113.3 kfile/s, 133 MB/s |  |
| pbir::write_dir (disk), 10 pages | 60.3 ms (75.9 ms) | 6.9 ms (8.2 ms) | 3.3 kvisual/s, 4.2 MB/s / 29.1 kvisual/s, 36 MB/s |  |
| pbir::validate_documents (schemas), 10 pages | 18.1 ms (22.3 ms) | 10.2 ms (13.4 ms) | 11.9 kfile/s, 14 MB/s / 21.0 kfile/s, 24 MB/s | issues=0 |
| report.validate (schemas + model fields), 10 pages | 25.9 ms (30.4 ms) | 14.6 ms (17.7 ms) | 7.7 kvisual/s / 13.7 kvisual/s | errors=0 |
| file.open (PBIP: TMDL + PBIR), 10 pages | 38.6 ms (42.3 ms) | 9.2 ms (11.4 ms) | 5.2 kvisual/s / 21.6 kvisual/s |  |
| file.save after a visual move (PBIR rewrite), 10 pages | 73.1 ms (94.9 ms) | 10.5 ms (15.4 ms) | 2.7 kvisual/s / 19.1 kvisual/s |  |
| CLI validate-report, 10 pages | 92.9 ms (104.1 ms) | 34.1 ms (41.3 ms) | 2.2 kvisual/s / 5.9 kvisual/s |  |
| build via page.add/visual.add commands, 100 pages | 25.3 ms (36.1 ms) | 20.2 ms (20.7 ms) | 83.3 kcmd/s / 104.0 kcmd/s |  |
| pbir::read_dir, 100 pages | 274.7 ms (291.7 ms) | 71.3 ms (75.1 ms) | 7.3 kvisual/s, 9.1 MB/s / 28.1 kvisual/s, 35 MB/s | 2105 files, 2432 KB |
| pbir::write_documents, 100 pages | 25.6 ms (28.9 ms) | 19.3 ms (21.6 ms) | 82.1 kfile/s, 97 MB/s / 109.1 kfile/s, 129 MB/s |  |
| pbir::write_dir (disk), 100 pages | 524.8 ms (2.24 s) | 78.1 ms (90.1 ms) | 3.8 kvisual/s, 4.7 MB/s / 25.6 kvisual/s, 32 MB/s |  |
| pbir::validate_documents (schemas), 100 pages | 159.7 ms (168.6 ms) | 88.3 ms (91.3 ms) | 13.2 kfile/s, 16 MB/s / 23.8 kfile/s, 28 MB/s | issues=0 |
| report.validate (schemas + model fields), 100 pages | 250.4 ms (272.6 ms) | 162.1 ms (174.3 ms) | 8.0 kvisual/s / 12.3 kvisual/s | errors=0 |
| file.open (PBIP: TMDL + PBIR), 100 pages | 346.7 ms (399.6 ms) | 87.7 ms (95.5 ms) | 5.8 kvisual/s / 22.8 kvisual/s |  |
| file.save after a visual move (PBIR rewrite), 100 pages | 706.6 ms (977.3 ms) | 139.9 ms (157.5 ms) | 2.8 kvisual/s / 14.3 kvisual/s |  |
| CLI validate-report, 100 pages | 685.6 ms (826.3 ms) | 292.1 ms (309.1 ms) | 2.9 kvisual/s / 6.8 kvisual/s |  |

### Process start and projects (end to end)

| Case | Windows median (p95) | WSL median (p95) | Throughput (Windows / WSL) | Notes |
|---|---:|---:|---|---|
| CLI bicraft-cli --version (process start) | 28.6 ms (36.5 ms) | 2.3 ms (3.1 ms) | 35 process/s / 435 process/s |  |
| CLI validate-dax, 1 expression, no model | 27.5 ms (43.1 ms) | 2.7 ms (3.4 ms) | 36 process/s / 374 process/s |  |
| CLI validate-model, 1000 measures | 60.4 ms (79.8 ms) | 45.8 ms (59.2 ms) | 16.5 kmeasure/s / 21.8 kmeasure/s |  |
| CLI validate-model, 10000 measures | 320.7 ms (356.5 ms) | 262.0 ms (418.2 ms) | 31.2 kmeasure/s / 38.2 kmeasure/s |  |
| project.new from model.bim, 100 tables (in-process) | 253.0 ms (275.0 ms) | 27.5 ms (39.2 ms) | 395 table/s / 3.6 ktable/s |  |
| CLI new-project --open model.bim, 100 tables | 187.9 ms (207.5 ms) | 46.4 ms (52.0 ms) | 532 table/s / 2.2 ktable/s |  |
| edit loop ×100 (measure.add → file.save → report.validate), in-process | 5.75 s (10.51 s) | 2.01 s (2.09 s) | 17 iteration/s / 50 iteration/s |  |
| edit loop ×100, one `bicraft-cli run` batch (300 commands) | 4.71 s (4.95 s) | 2.21 s (2.25 s) | 21 iteration/s / 45 iteration/s |  |
| edit loop ×100, 100 separate `bicraft-cli run` processes | 10.15 s (15.43 s) | 3.83 s (3.91 s) | 10 iteration/s / 26 iteration/s |  |

### The app: its start and a file's first page (2026-12-23)

From the double click to the first page with its data, on the Windows laptop, medians of 5 starts before
and after `perf/start-and-open`: a report of 1 M rows (PBIX) 1.32 → 0.60 s, of 10 M rows 2.52 → 0.63 s, a
small one 0.71 → 0.49 s, the start screen 0.58 → 0.50 s. How it was measured, the processor time and each step:
[ui-perf.md](ui-perf.md#measured-on-2026-12-23-starting-and-opening).

### Where the time of a frame goes (2026-12-24)

`crates/ui/src/tests/frame_cost_tests.rs` draws the window (1600 × 960, one pixel a point) with no GPU and no
accessibility tree, on six documents unlike each other, and times each frame's pass and tessellation.
**Measured** on Linux, 4 virtual cores (Xeon at 2.30 GHz), a release build without link-time optimization
(16 units), the build before (`lead-merge-1223f`) and the one after in turns, five runs of each, nothing else running.
A frame's median in ms, pass and tessellation together, and the range of the runs' medians:

| Document, what is done in it | Before | After |
|---|---:|---:|
| A page of 60 visuals: drawn again with nothing changed | 4.81 (4.61–5.65) | 1.21 (1.00–1.30) |
| the same, a visual dragged | 5.86 (4.98–6.75) | 1.50 (1.26–1.60) |
| The Data view of 1,000,000 rows: nothing changed | 0.77 (0.66–0.83) | 0.65 (0.48–0.71) |
| the same, scrolled by the wheel | 1.16 (1.12–1.44) | 1.25 (1.02–1.34) |
| The Model view of 500 tables: nothing changed | 10.19 (8.49–12.87) | 9.93 (8.66–10.81) |
| the same, the diagram panned | 9.68 (7.78–10.56) | 9.12 (8.55–9.54) |
| A measure of 10,000 lines in the open formula bar: nothing changed | 7.67 (6.74–8.26) | 5.86 (5.61–7.95) |
| the same, typing | 8.97 (8.05–9.85) | 7.56 (7.09–8.62) |
| A page and a model in Arabic, read from right to left: nothing changed | 1.67 (1.36–1.75) | 0.79 (0.72–1.12) |
| the same, the pointer over the visuals | 1.75 (1.65–1.87) | 0.94 (0.86–1.02) |
| A page of 10 visuals whose data keeps changing: nothing changed | 2.06 (1.77–2.10) | 0.90 (0.77–1.03) |
| the same, new data as soon as the last is there | 5.18 (5.07–5.64) | 3.45 (3.30–3.72) |

Where the ranges overlap (the Data and Model views, and in part the long measure) no difference is shown.

What a frame of the second line of each pair spends, in per cent of its samples (`perf`, 1,500 a second for 3 s, one
run each, before → after): a sample belongs to the innermost of the four on its stack, with what it calls (copies,
allocations); "layout" is egui's own.

| Document | Our code | Layout | Text | Tessellation |
|---|---:|---:|---:|---:|
| 60 visuals | 82 → 54 | 9 → 30 | 2 → 4 | 7 → 12 |
| 1,000,000 rows | 17 → 15 | 23 → 25 | 40 → 43 | 20 → 17 |
| 500 tables | 43 → 38 | 32 → 32 | 5 → 5 | 21 → 25 |
| 10,000 lines | 23 → 15 | 10 → 11 | 63 → 71 | 5 → 4 |
| Arabic | 52 → 41 | 23 → 40 | 4 → 6 | 22 → 14 |
| Changing data | 64 → 54 | 22 → 33 | 1 → 2 | 13 → 11 |

**An idle window draws nothing**: 0 frames in ten seconds of its clock on five documents, and about two a second for the
caret of the measure being edited. One did not: a visual held still in the middle of a move or a resize had
the window drawn without end (599 frames in ten seconds); it is 0 now.

What changed, no pixel of the 23 pictures compared (the six documents still, after the pointer crossed the window, at
work and after it) being different:

- The page shown was copied whole, its visuals' rows included, twice a frame, to read its size and its filters; the
  selected visual, twice more. They are read in place.
- The icons (a hundred and more in a window) were computed and cut into triangles at every frame. One that stays where it
  is keeps its triangles (`crates/ui/src/icon_cache.rs`).
- A command is found by its id in a table, the page shown without listing every page's names.

Each of the two large ones holds on three documents, measured apart at the gate's sizes, nine runs of each build in
turns (medians in ms, nothing changed in the document): without the copies, 60 visuals 5.51 → 1.49, changing data
2.06 → 1.31, Arabic 1.61 → 1.32; with the icons kept as well, 1.25, 0.86 and 0.99, and 0.67 for the Data view's 0.77.

What a single document would gain from was left ([G514](gaps-done.md#g514-what-a-frame-still-spends-on-a-long-text-and-a-large-model-2026-12-24-closed-2026-12-31)).
How to run it: [ui-perf.md](ui-perf.md#where-the-time-of-a-frame-goes).

### MCP (stdio, one session)

| Case | Windows median (p95) | WSL median (p95) | Throughput (Windows / WSL) | Notes |
|---|---:|---:|---|---|
| 100 validate_dax calls, no model (process start included) | 24.9 ms (28.1 ms) | 5.6 ms (6.5 ms) | 4.0 kcall/s / 18.0 kcall/s |  |
| 100 tool calls on the 10-page project (open_file, 50 add_measure, 49 validate_dax) | 614.4 ms (3.72 s) | 27.7 ms (30.6 ms) | 163 call/s / 3.6 kcall/s |  |

### XPress9 (DataModel framing, single-threaded)

Re-measured on 2026-10-14 after the G6 fix (`cargo xtask bench --filter XPress9`; default
`CompressionMode::Fast`). The full-run numbers before the fix are in the hot spots above.
The decompress rows predate the fast decoder (hot spot 5), which makes them 4–6× faster on
multi-chunk inputs.

| Case | Windows median (p95) | WSL median (p95) | Throughput (Windows / WSL) | Notes |
|---|---:|---:|---|---|
| compress 1 MB | 15.0 ms (22.3 ms) | 18.8 ms (37.9 ms) | 70 MB/s / 56 MB/s | 528 KB out |
| decompress 1 MB | 5.6 ms (6.1 ms) | 6.1 ms (28.0 ms) | 188 MB/s / 171 MB/s | ratio 1.94 |
| compress 16 MB | 56.9 ms (110.7 ms) | 94.2 ms (178.0 ms) | 295 MB/s / 178 MB/s | 8464 KB out |
| decompress 16 MB | 145.1 ms (191.2 ms) | 90.1 ms (150.6 ms) | 116 MB/s / 186 MB/s | ratio 1.94 |
| compress 64 MB | 335.5 ms (356.1 ms) | 285.2 ms (338.0 ms) | 200 MB/s / 235 MB/s | 33873 KB out |
| decompress 64 MB | 631.2 ms (658.0 ms) | 470.0 ms (476.6 ms) | 106 MB/s / 143 MB/s | ratio 1.93 |

### PBIX (synthetic)

| Case | Windows median (p95) | WSL median (p95) | Throughput (Windows / WSL) | Notes |
|---|---:|---:|---|---|
| Package::read_bytes (ZIP), small (fixture model) | 38.9 µs (58.0 µs) | 15.8 µs (19.7 µs) | 128.5 kpart/s, 105 MB/s / 316.9 kpart/s, 259 MB/s |  |
| read_model (XPress9 + ABF + SQLite), small (fixture model) | 576.6 µs (668.8 µs) | 314.1 µs (530.7 µs) | 5.8 MB/s / 11 MB/s | 2 tables, 2 measures |
| read_report, small (fixture model) | 6.9 µs (12.3 µs) | 4.0 µs (7.0 µs) |  /  | 1 pages, 0 visuals |
| write_model (+1 measure: SQLite + ABF + XPress9), small (fixture model) | 6.0 ms (6.3 ms) | 3.9 ms (4.9 ms) | 0.6 MB/s / 0.9 MB/s | 3 KB DataModel |
| Package::to_bytes (ZIP), small (fixture model) | 60.2 µs (71.6 µs) | 30.0 µs (38.4 µs) | 68 MB/s / 136 MB/s |  |
| CLI inspect, small (fixture model) | 25.9 ms (33.6 ms) | 3.4 ms (4.2 ms) | 0.2 MB/s / 1.2 MB/s |  |
| CLI run --open … measure.add --save (in place), small (fixture model) | 42.0 ms (44.7 ms) | 13.4 ms (15.5 ms) | 0.1 MB/s / 0.3 MB/s |  |
| Package::read_bytes (ZIP), 1,000 measures + 32 MB storage | 15.8 ms (16.1 ms) | 26.3 ms (28.3 ms) | 317 part/s, 1079 MB/s / 190 part/s, 646 MB/s |  |
| read_model (XPress9 + ABF + SQLite), 1,000 measures + 32 MB storage | 314.1 ms (320.2 ms) | 198.6 ms (250.1 ms) | 54 MB/s / 86 MB/s | 2 tables, 1002 measures |
| read_report, 1,000 measures + 32 MB storage | 10.6 µs (14.1 µs) | 4.3 µs (34.1 µs) |  /  | 1 pages, 0 visuals |
| write_model (+1 measure: SQLite + ABF + XPress9), 1,000 measures + 32 MB storage | 881.0 ms (894.2 ms) | 750.4 ms (906.2 ms) | 19.8 MB/s / 23.2 MB/s | 17016 KB DataModel; re-measured 2026-10-14 after the G6 fix (was 11.02 s / 8.01 s) |
| Package::to_bytes (ZIP), 1,000 measures + 32 MB storage | 7.4 ms (9.0 ms) | 12.9 ms (16.1 ms) | 2299 MB/s / 1319 MB/s |  |
| CLI inspect, 1,000 measures + 32 MB storage | 240.3 ms (261.9 ms) | 251.2 ms (268.5 ms) | 71 MB/s / 68 MB/s |  |
| CLI run --open … measure.add --save (in place), 1,000 measures + 32 MB storage | 6.76 s (11.35 s) | 5.94 s (14.70 s) | 2.5 MB/s / 2.9 MB/s |  |

### SQLite (pure Rust)

| Case | Windows median (p95) | WSL median (p95) | Throughput (Windows / WSL) | Notes |
|---|---:|---:|---|---|
| DatabaseBuilder: 200000 rows × 5 columns | 484.3 ms (644.6 ms) | 209.6 ms (222.3 ms) | 413.0 krow/s, 29 MB/s / 954.2 krow/s, 67 MB/s |  |
| Database::open + scan 200000 rows | 101.0 ms (111.8 ms) | 56.2 ms (70.6 ms) | 2.0 Mrow/s, 139 MB/s / 3.6 Mrow/s, 249 MB/s |  |

### VertiPaq column decode (synthetic hybrid RLE + bit-packed)

| Case | Windows median (p95) | WSL median (p95) | Throughput (Windows / WSL) | Notes |
|---|---:|---:|---|---|
| data ids only, 8 M rows | 41.8 ms (65.3 ms) | 11.9 ms (14.5 ms) | 200.5 Mcell/s, 145 MB/s / 704.7 Mcell/s, 511 MB/s | 5 MB .idf |
| value-encoded column, 8 M rows | 157.7 ms (237.6 ms) | 182.1 ms (198.1 ms) | 53.2 Mcell/s, 39 MB/s / 46.1 Mcell/s, 33 MB/s |  |
| hash-encoded column (1,000-value dictionary), 8 M rows | 133.0 ms (143.8 ms) | 177.5 ms (220.8 ms) | 63.1 Mcell/s, 46 MB/s / 47.3 Mcell/s, 34 MB/s |  |

### Real file (local only; timings and counts only)

| Case | Windows median (p95) | WSL median (p95) | Throughput (Windows / WSL) | Notes |
|---|---:|---:|---|---|
| Package::read_bytes (ZIP), real sample | 2.7 ms (2.9 ms) | 2.5 ms (5.0 ms) | 53.0 kpart/s, 103 MB/s / 57.5 kpart/s, 112 MB/s |  |
| read_model (XPress9 + ABF + SQLite), real sample | 13.8 ms (15.8 ms) | 5.3 ms (6.1 ms) | 9.4 MB/s / 25 MB/s | 8 tables, 25 measures |
| read_report, real sample | 13.3 ms (16.4 ms) | 4.2 ms (4.4 ms) | 8.7 kvisual/s / 27.1 kvisual/s | 10 pages, 115 visuals |
| write_model (+1 measure: SQLite + ABF + XPress9), real sample | 65.3 ms (78.2 ms) | 32.1 ms (34.6 ms) | 2.0 MB/s / 4.1 MB/s | 127 KB DataModel |
| Package::to_bytes (ZIP), real sample | 9.4 ms (20.2 ms) | 6.8 ms (7.2 ms) | 29 MB/s / 41 MB/s |  |
| CLI inspect, real sample | 76.8 ms (79.6 ms) | 189.8 ms (196.4 ms) | 3.6 MB/s / 1.5 MB/s |  |
| CLI validate-model, real sample | 86.3 ms (98.6 ms) | 184.3 ms (197.4 ms) | 3.2 MB/s / 1.5 MB/s |  |
| CLI validate-report, real sample | 101.5 ms (119.6 ms) | 225.4 ms (256.8 ms) | 2.8 MB/s / 1.2 MB/s |  |

## Concurrency on one workspace (2026-10-28)

`cargo xtask concurrency-bench` measures `bicraft-cli serve` with several calls on one workspace
(`docs/dev/web-deployment.md`, "Concurrency on one workspace"). It reports BIcraft figures only.

```text
cargo xtask concurrency-bench --bin target/release/bicraft-cli --data <bench-data>/r10m/bench.pbix
                              [--base-bin <main build>] [--parallel 4] [--rounds 2]
                              [--queries Q01,Q05,...] [--long QID|DAX] [--json OUT]
```

Each query of `xtask/engine-bench/queries.json` is measured against one fresh server per mode.
There are two modes: reads one at a time (`--max-concurrent-reads 1`) and reads side by side
(`--max-concurrent-reads N`). For each mode the bench measures:

- **Batches.** `N` identical `evaluate_dax_query` calls are sent at once, cold (`dax.clear_cache`
  before the batch) and warm.
- **Same answers.** Every answer of both modes is compared byte for byte with the first
  serialized one; a difference fails the run.
- **A short read behind a long one** (`--long`). It is sent 20 ms after the long one starts.
- **One query alone,** this build and `--base-bin`.
- **Peak memory** (working set, VmHWM on Linux). The fact's columns are not decoded yet: one cold
  query is compared with `N` cold identical queries at once.

All calls go over loopback HTTP and include their HTTP cost.

**Machine and data.** The machine of this page; 10 M fact rows (`bench-data/r10m`); `N` = 4; 3
rounds, medians. Timed under `bench-quiet`: no build and no other heavy process running (CPU load
1 % at the end). Final build: forks read the aggregations' snapshot and wait up to 50 ms for the
main state.

| What | Reads one at a time | Reads side by side |
|---|---:|---:|
| Short read (Q01) 20 ms after a 1.6 s query | 1,590 ms | **64 ms** |
| Short read (Q05) behind it | 1,625 ms | **87 ms** |
| Short read (Q07) behind it | 1,579 ms | **94 ms** |
| Short read (Q13) behind it | 1,588 ms | **75 ms** |
| The 1.6 s query itself | 1.60–1.64 s | 1.64–1.69 s |
| 4 × Q01 at once, cold / warm | 18.0 / 15.5 ms | 16.4 / 15.5 ms |
| 4 × Q05 at once, cold / warm | 43.5 / 33.6 ms | 37.4 / **25.5 ms** |
| 4 × Q07 at once, cold / warm | 33.3 / 14.1 ms | 39.0 / **11.6 ms** |
| 4 × Q13 at once, cold / warm | 36.6 / 23.9 ms | 30.5 / 24.7 ms |

- **What changes for users.** A short read no longer waits for a long one: ×17 to ×25 here. It
  answers in its own time plus at most 50 ms. Before forking, an evaluation waits that long for
  the main state, whose result caches answer a warm query in a few ms. The long query is
  unchanged.
- **Identical short queries at once.** These queries take 4 to 30 ms each, and one call has a
  fixed cost of about 8 ms (below). Warm batches side by side against one at a time:
  - Q05 ×1.32 and Q07 ×1.22, both answered from the report-derived aggregations, which the
    evaluations running beside the main state read too;
  - Q01 ×1.00, Q13 ×0.97 (within noise).

  Cold batches: ×0.85 to ×1.20. Q07, the ×0.85 case, ran 3 more times quiet: cold ×0.96, ×1.10 and
  ×0.91 (32.2/33.5, 32.6/29.5 and 32.2/35.2 ms one at a time / side by side), so noise; warm
  ×1.21, ×2.71 and ×1.31.
- **First run of this bench.** Before forks read the aggregations and waited 50 ms, warm Q07 and
  Q05 batches were slower side by side (×0.45 and ×0.79), and short reads behind the long one
  took 9–33 ms.
- **Answers.** Identical in both modes, for every query, every round.
- **Peak memory** (Q05, 4 cold at once against 1): 259 MiB against 254 MiB. Concurrent
  evaluations that miss the same column decode it once ("one read per column"). Before that, on
  1 M rows, four Q01 at once peaked at 80 MiB against 48 MiB for one.

**The per-call floor.** Every `tools/call` over HTTP took about 60–75 ms, even `list_commands`
on an empty workspace.

- **Cause.** The call joined its connection watcher, which polls the socket with a 50 ms read
  timeout. Discovery and `tools/list` have no watcher and took 6–12 ms.
- **Fix.** The watcher now runs on a thread of its own: the call marks it finished and goes on,
  and the watcher stops at its next poll. A mutex orders SSE keepalives before the answer. Nothing
  busy-waits.
- **Measured** with curl on loopback, median of 21 calls (this build against `main`):

| Call | `main` | This build |
|---|---:|---:|
| `tools/call list_commands`, empty workspace | 67.3–74.9 ms | **7.3–15.1 ms** |
| `tools/list` (no watcher, reference) | 7.2–12.0 ms | 5.8–10.2 ms |
| `evaluate_dax_query` alone on 10 M, warm, Q01 / Q05 / Q07 / Q13 | 58–67 / 76–80 / 66–67 / 73–74 ms | **15 / 15 / 15 / 15 ms** |

## CSV ingestion (2026-11-04)

`cargo xtask csv-bench --csv FILE [--reader m|csv] [--runs N]` (`xtask/src/csv_bench.rs`) loads
the engine bench's `Ventes.csv` (`cargo xtask engine-bench gen --rows N --out DIR`: a date, four
whole numbers, a currency; 34 MB at 1 M rows, 348 MB at 10 M, 1.78 GB at 50 M) into a
`TableData`. Each run is a fresh process, so the peak working set is the run's own.

- `m`: the query the engine bench writes (`Csv.Document` with `QuoteStyle.None`,
  `Table.PromoteHeaders`, `Table.TransformColumnTypes` in en-US), as `table.import {m}` and
  `model.refresh` run it.
- `csv`: `bicraft_data::csv::read_csv` (`table.import {csv}`) with the same column types.

Before is `main` at 9bde25a, after is the fast CSV path
([formats/data-sources.md](../formats/data-sources.md), *Fast CSV loading*). The row, step, time
and file-size caps are lifted for both, separate target dirs, release builds, medians of 3 on
the machine of the engine bench below (20 threads), under the bench-quiet lock with no build
running. Both builds load the same values (checksums of the whole numbers, the currency and
the dates equal at every size).

| Rows | Reader | Before | After | Speed-up | Peak memory before → after |
|---:|---|---:|---:|---:|---:|
| 1 M | `m` | 3.90 s | 0.100 s | ×39 | 761 MB → 215 MB |
| 10 M | `m` | 46.5 s | 0.725 s | ×64 | 7.39 GB → 1.48 GB |
| 50 M | `m` | not run (refused over 256 MiB; about 37 GB) | 3.76 s (worst 4.39 s) | | 6.95 GB |
| 1 M | `csv` | 0.983 s | 0.095 s | ×10 | 367 MB → 182 MB |
| 10 M | `csv` | 11.3 s | 0.697 s | ×16 | 3.64 GB → 1.73 GB |

- **Where the time went.** The evaluator built an M value per cell (records, then a type
  conversion step), on one thread, and held several copies; `read_csv` kept a `String` per
  field until the column was typed. The fast path parses chunks on all cores and types each
  field straight into its column.
- **Where the memory goes now.** The table itself: 24 bytes a cell (`CellValue`), 1.44 GB for
  the 60 M cells at 10 M rows, plus one 64 MiB region and its chunks. `read_csv` also holds
  its input. A columnar target (typed vectors or codes and a dictionary, as the storage engine
  keeps them) would take the 10 M table to about 0.3 GB; `TableData` is the interface of every
  loader, so that is a separate change.
- 50 M with `csv` was not run: the input (1.78 GB) and the table (about 7.2 GB) did not fit the
  free memory of the machine during the run.

### CSV fields read in place, block by block (2026-12-23)

`cargo run --release -p bicraft-data --example load_bench -- Ventes.csv` loads the same file by the
same query as a refresh receives it (`load_m_chunks`), one load per process, and gives its
time, processor time, peak memory and a checksum of the values
([formats/data-sources.md](../formats/data-sources.md), *Fast CSV loading*). Without and with the
change in turn, five runs each, same checksums:

| Machine | Rows | Time before → after | Processor time | Peak memory |
|---|---:|---:|---:|---:|
| 4 threads (AMD Ryzen 3 3200U, Linux), nothing else running | 10 M | 3.59–3.98 s → 0.51–0.54 s (×7) | 9.4–10.5 s → 1.9–2.0 s | 1,550 MB → 511 MB |
| the same | 1 M | 0.40–0.49 s → 0.08 s (×5) | 0.96–1.23 s → 0.20–0.23 s | 205 MB → 85 MB |
| 20 threads (the machine above, Windows), other builds using all of it | 10 M | 3.29–5.23 s → 0.40–0.70 s | 8.8–9.0 s → 1.2–1.4 s | 1,470 MB → 561 MB |

- **Where the time went**, from loads with fewer types (10 M rows on Windows, processor time): a
  text per cell for every column 10.7 s; the four whole numbers typed 7.0 s; the dates too
  6.8 s; the amounts too 8.7 s. So parsing the amounts as doubles took 2 to 3 s of it, and most of the
  rest was cells of 24 bytes and texts, each allocated, written to new memory and freed.
- **What changed.** Numbers and dates are computed from the bytes of the file as they are
  recognised; columns are one machine number per row, or texts and codes; the file is read in
  blocks of 4 MiB that are used again, instead of regions of 64 MiB, by a thread of its own.

### JSON, Excel and database files into packed columns (2026-12-23)

`load_bench` over the same columns and a text of 500 distinct values, generated for the measure, on
a shared cloud machine of 4 threads (Linux; release build without link-time optimisation).
Without and with the change in turn, five runs each, median (range), same checksums
([formats/data-sources.md](../formats/data-sources.md), *Fast Excel and JSON loading*):

| Source | Rows × columns | Before | After | Peak memory |
|---|---:|---:|---:|---:|
| JSON list of records, 125 MB | 1 M × 7 | 1.31 s (1.23–1.40) | 0.28 s (0.26–0.30) | 458 → 299 MB |
| Worksheet | 0.5 M × 7 | 0.74 s (0.71–0.78) | 0.36 s (0.35–0.42) | 166 → 62 MB |
| Connector handing over rows of values (made by the bench, counted) | 2 M × 6 | 1.34 s (1.29–1.70) | 0.93 s (0.92–1.11) | 367 → 108 MB |
| SQLite table | 1 M × 7 | 2.98 s (2.45–3.16) | 0.68 s (0.62–0.73) | 638 → 137 MB |
| DuckDB table | 1 M × 7 | 2.09 s (1.89–2.15) | 0.91 s (0.89–0.95) | 455 → 163 MB |

- **Where the time went** (instructions counted on 40,000 rows). JSON: a decimal parsed for each
  number and the UTF-8 of each text checked again, all on one thread. Excel: the tokens of each cell,
  searched one character at a time. SQLite and DuckDB: a value, an M value and a loaded cell for each
  cell, each allocated and freed, then a code looked up by blocks.
- **Into a PBIX** (`refresh_bench`, the last of two refreshes, one run of each build): JSON 2.49 → 0.70 s,
  worksheet 1.19 → 0.71 s, SQLite 2.71 → 1.08 s, DuckDB 2.37 → 1.03 s. The column files are the same byte
  for byte, as are those of a filtered JSON list and of the `rows`, `wide`, `merge` and `shape`
  queries of `m_steps_bench`.
- **Not changed then.** `table.import {csv}`: next section.

### Columns read back, literals and views into columns (2026-12-23)

`crates/engine/examples/import_bench.rs` and `load_bench`, on a shared cloud machine of 4 threads (Linux;
release builds without link-time optimisation), without and with the change in turn, median (range), five
runs each and six of the refresh, same checksums
([storage-engine.md](storage-engine.md), [formats/data-sources.md](../formats/data-sources.md#fast-reading-of-table-literals),
[formats/local-sql.md](../formats/local-sql.md#evaluation-and-limits)):

| What | Before | After | Peak memory |
|---|---:|---:|---:|
| `table.import {csv}`, 100,000 rows × 7 (6 MB) | 2.34 s (2.18–2.47) | 0.26 s (0.24–0.31) | 376 → 101 MB |
| `relationship.add` to the key of 500,000 clients, two CSV tables never saved | 3.26 s (3.10–3.63) | 0.44 s (0.40–0.45) | 442 → 196 MB |
| Refresh of 100,000 clients that recomputes a column of 1,000,000 sales, 7 stored columns read back | 17.1 s (16.3–20.2) | 6.2 s (5.6–6.7) | 1.6–2.0 → 1.4–1.6 GB |
| Connector whose 6 columns say no type, 1,000,000 rows of values | 0.86 s (0.83–1.04) | 0.61 s (0.56–0.71) | 213 → 65 MB |
| SQLite view `SELECT *`, 500,000 rows × 7 | 2.85 s (2.62–2.90) | 0.69 s (0.65–0.73) | 653 → 165 MB |
| SQLite view, four columns, an expression and a `WHERE` (350,000 rows kept) | 2.49 s (2.32–2.51) | 0.65 s (0.56–0.72) | 511 → 98 MB |
| SQLite statement, four columns and a `WHERE` | 1.97 s (1.95–2.42) | 0.48 s (0.45–0.56) | 584 → 61 MB |
| SQLite statement grouped by a text of 200,000 values | 2.34 s (2.22–2.37) | 1.96 s (1.93–2.11) | 562 → 563 MB |
| DuckDB, the same four | 2.79, 2.06, 1.82, 2.48 s | 0.70, 0.68, 0.61, 2.08 s | 658, 500, 583, 566 → 150, 122, 121, 568 MB |

- **Import.** The literal was made cell by cell, read back by the evaluator, then analysed whole by the
  M checker for the name of one step. It is written into one text, read into columns, and the checker is asked
  only when the text can hold that name.
- **Relationship.** Every column of the clients was loaded as cells and coded, their unique names above
  all. Read by chunks, only the key is kept.
- **Refresh.** Each stored column was expanded to a value per row and coded from them, once for the
  writer and once for the evaluator, and the writer made and kept a key of each distinct text to find those it
  stores as one. Loading 7.2–9.4 s → 2.6–3.1 s, encoding 8.4–10.3 s → 2.7–3.2 s. The tables' files are the
  same byte for byte.
- **Left as it was.** A connector whose columns have types: 0.44–0.55 s in both.

### The loading lots on one tree (2026-12-23)

The section above was measured on a branch; [Power Query's remaining steps](#the-remaining-steps-2026-12-23) and the
local SQL's new forms were on another. `load_bench` on each and on both together: release builds, a cloud machine of 4
threads (Linux), five runs each in turn, median (range) in seconds, same checksums:

| What | Without the section above | Without the steps | Both | Peak memory |
|---|---:|---:|---:|---:|
| Connector, 6 columns of no type, 1,000,000 rows | 0.541 (0.448–0.629) | 0.289 (0.279–0.297) | 0.302 (0.280–0.305) | 213, 64, 64 MB |
| Connector, a filter and an added column over 1,000,000 rows | 0.465 (0.445–0.479) | 0.917 (0.890–1.077) | 0.461 (0.428–0.534) | 141, 333, 144 MB |
| The same over columns of no type | 0.453 (0.426–0.466) | 0.921 (0.874–0.972) | 0.443 (0.439–0.459) | 117, 332, 118 MB |
| SQLite view `SELECT *`, 500,000 rows × 7 | 1.468 (1.432–1.504) | 0.255 (0.255–0.261) | 0.261 (0.258–0.268) | 661, 102, 102 MB |
| SQLite view, an expression and a `WHERE` | 1.320 (1.309–1.347) | 0.298 (0.296–0.303) | 0.304 (0.299–0.308) | 508, 83, 83 MB |
| SQLite statement with a `WHERE` | 1.054 (1.039–1.061) | 0.247 (0.246–0.249) | 0.249 (0.248–0.250) | 508, 83, 83 MB |
| DuckDB view `SELECT *`, 500,000 rows × 7 | 1.276 (1.243–1.344) | 0.320 (0.301–0.329) | 0.317 (0.305–0.320) | 640, 139, 138 MB |
| DuckDB view, an expression and a `WHERE` | 1.207 (1.162–1.281) | 0.320 (0.312–0.327) | 0.339 (0.314–0.342) | 493, 121, 121 MB |
| DuckDB statement with a `WHERE` | 0.982 (0.977–1.029) | 0.296 (0.291–0.310) | 0.302 (0.299–0.312) | 466, 113, 116 MB |

- **The same on the three** (1,000,000 rows of 6 columns): CSV 0.030 s, JSON 0.13 s, Parquet 0.015 s, a DuckDB table
  0.024 s, a SQLite table 0.167, 0.157 and 0.171 s, `import` 0.30 s; 2,000,000 typed rows of a connector 0.42–0.45 s;
  a statement grouped by a text of 500 values 0.60–0.66 s, its groups in SQLite's order since the local
  SQL's new forms.
- **The canonical form of a column's texts** (`TextStorage::changed`), which both had made faster, each its
  own way: 1,000,000 distinct texts, two runs of seven each in turn, medians in milliseconds:

  | Texts | Culture | Without the section above | Without the steps | Both |
  |---|---|---:|---:|---:|
  | 20 characters | en-US | 54, 55 | 52, 53 | 31, 39 |
  | 20 characters | fr-FR | 807, 810 | 463, 405 | 77, 78 |
  | 90 characters | en-US | 116, 87 | 142, 122 | 52, 52 |
  | 90 characters | fr-FR | 424, 360 | 1,532, 1,354 | 207, 257 |
  | each in two cases | en-US | 376, 587 | 798, 812 | 377, 373 |

  Hashes are made on several threads, eight bytes at a time in en-US, over the bytes of the weights elsewhere; a
  key made for each text had the threads wait for one another
  ([G456](gaps-done.md#g456-threads-that-make-collation-keys-wait-for-one-another-2026-12-23-closed-2027-01-01)).

### Two load lots on one tree (2026-12-24)

One lot made the forms other programs write as fast as our own (`crates/data/src/m/written.rs`), another the texts of a
CSV file and the columns of a Parquet file that were still loaded value by value (G248, G262). `load_bench query` on
each and on both together: files of 1,000,000 rows made for this, release builds, a cloud machine of 4 threads
(Linux) with nothing else running, four runs each in turn, median (range) in seconds:

| File | The forms alone | The texts and columns alone | Both | Peak memory |
|---|---:|---:|---:|---:|
| CSV, the bench's own columns and a text of few values | 0.043 (0.043–0.047) | 0.040 (0.037–0.042) | 0.038 (0.036–0.042) | 79, 77, 79 MB |
| CSV, four columns of text, two of them of many values | 0.085 (0.080–0.088) | 0.052 (0.049–0.059) | 0.052 (0.051–0.054) | 166, 111, 111 MB |
| CSV, dates, dates with a time and decimals as written in French | 0.058 (0.056–0.058) | 0.419 (0.405–0.423) | 0.059 (0.056–0.067) | 75, 75, 75 MB |
| CSV, doubles in full, exponents, whole numbers of 19 digits, truth values, quoted numbers | 0.082 (0.081–0.084) | 0.074 (0.067–0.076) | 0.065 (0.063–0.066) | 85, 85, 85 MB |
| CSV, months by name, `NULL`, times ending in `Z` or with milliseconds, per cent, an empty column | 0.121 (0.118–0.124) | 0.247 (0.236–0.255) | 0.119 (0.113–0.129) | 88, 84, 88 MB |
| CSV in UTF-16 | 0.061 (0.055–0.066) | 0.134 (0.130–0.141) | 0.055 (0.051–0.056) | 69, 156, 81 MB |
| Parquet, ten columns: dates, times, truth values, three of text, numbers | 0.510 (0.496–0.554) | 0.224 (0.223–0.232) | 0.170 (0.169–0.173) | 296, 170, 170 MB |
| The same with a type step | 0.938 (0.930–0.948) | 0.245 (0.237–0.257) | 0.191 (0.189–0.194) | 341, 171, 174 MB |

- **Same rows.** Every cell of the eight loads is the same with the forms alone and with both. The columns encoded
  from them (`load_bench model`) are the same byte for byte with the texts alone and with both, but for the
  French file, whose years of two digits only the forms' lot reads.

### Parquet pages decoded straight into the columns (2026-12-23)

The same program over a Parquet file of the same rows (laid out as files usually are: Snappy, a
dictionary per column then plain pages once it is over 1 MiB, row groups of 1,048,576 rows; 142 MB
at 10 M rows), on the machine of 4 threads above with nothing else running, without and with the change in turn, five runs each, same
checksums ([formats/parquet.md](../formats/parquet.md), *Large files*):

| Rows | Time before → after | Processor time | Peak memory |
|---:|---:|---:|---:|
| 10 M | 0.71–0.94 s → 0.22–0.23 s (×3.3) | 1.9–2.5 s → 0.76–0.77 s | 522 MB → 369 MB |
| 1 M | 0.106–0.119 s → 0.033–0.050 s (×3) | 0.17–0.19 s → 0.07–0.09 s | 64 MB → 51 MB |

- **What changed**, with the time of the 10 M rows after each step: Snappy copies whole words into a
  buffer of the page's size (472 → 978 MB/s on these pages, one thread), indices are unpacked
  eight at a time and put straight into the column, and the memory of pages and chunks is used again
  (0.31–0.34 s); the threads take a row group's columns one after the other, the largest first
  (about 0.25 s); a column with a small dictionary stays codes, half the memory of its numbers
  (0.22 s).
- **What is left.** The process spends 0.39–0.41 s in the system over its whole run (new memory for the
  320 MB of columns, the copy of the file, the memory given back). The two columns whose values
  hardly repeat take more than half of the rest, much of it Snappy.

### Tables of DuckDB and SQLite files (2026-12-23)

A table of 10 M rows and six columns loaded through the Navigator's query (`load_m_chunks`, every
chunk dropped), on a machine of 4 threads (Linux, a cloud container) with nothing else running, without and with the change
in turn, five runs each, medians with ranges. DuckDB: a date, two whole numbers, a DECIMAL(18,2), a text of five
values and a double (160 MB, written by DuckDB 2.0.1). SQLite: a rowid key, two whole numbers, a REAL, a text
and a NUMERIC (366 MB). Every cell of both loads hashes the same.

| File | Time before → after | Peak memory |
|---|---|---:|
| DuckDB | 10.35 s (10.17–10.61) → 0.29 s (0.28–0.31) | 4.07 GB → 0.22 GB |
| SQLite | 12.86 s (12.77–12.95) → 0.76 s (0.73–0.77) | 5.16 GB → 0.42 GB |

- **What changed.** The rows no longer go through a value per cell on one thread: blocks of the file
  are decoded and packed by every thread ([formats/data-sources.md](../formats/data-sources.md#fast-loading-of-database-files)).
- **What is left.** The file is read whole first, on one thread, and stays in memory: most of the SQLite peak.

### A CSV file into a PBIX (2026-12-23)

`bicraft-cli run --file build.json` over the same star schema (`Ventes` of 10 M rows and its three
dimensions, all from CSV files), from process start to the file saved and read back, on the same machine of
4 threads with nothing else running: each build in turn, three runs each. The 135 table files each
build stores are the same byte for byte.

| Build | Time | Processor time | Peak memory |
|---|---:|---:|---:|
| Before | 15.2–15.9 s | 33.9–34.9 s | 1.3 GB |
| CSV fields read in place (above) | 10.1–10.2 s | 23.0–23.5 s | 1.3 GB |
| Numbers coded together | 7.7–7.8 s | 17.5–17.8 s | 1.3 GB |
| Columns checked in one pass | 6.0–6.5 s (×2.5 in all) | 14.4–15.7 s | 1.3 GB |

- **Numbers coded together.** The encoder takes a column as its distinct values and a code per row.
  Each number was looked up by its hash, then by its value elsewhere in memory: up to 0.4 µs a row
  once the distinct ones no longer fit the processor's caches. A table now holds each number beside its
  code, and 64 rows are looked up at once, so that the reads overlap
  ([formats/data-sources.md](../formats/data-sources.md#from-the-columns-to-the-file)). Coding the 10 M rows
  of one column on one thread, while a build ran: 999,961 distinct whole numbers 3.8 s → 0.42 s,
  173,931 amounts 2.1–3.0 s → 0.32 s, 1,827 dates 0.65–0.71 s → 0.11–0.15 s, the columns of
  11 to 1,001 whole numbers 0.35–0.63 s → 0.07–0.19 s.
- **Columns checked in one pass.** Each encoded column is read back and compared with its values; its
  distinct ids were then looked for by hashing the id of every row. The comparison now gives them:
  0.09 to 0.72 s a column for 10 M rows, one thread, no longer spent. The numbers of a hierarchy
  are sorted on their bits: 0.94 s → 0.32 s for the 999,961.
- **What was left**, from a refresh of the file, which gives its phases: 1.2 s of loading, 4.1 s of
  encoding, 1.1 s of it compressing the 124 MB of the data model and checking it, and 0.8 s of writing and
  reading back.

### A CSV file into a PBIX, encoded by segment (2026-12-23)

The same command and data (`engine-bench gen`), before and after G262, on another machine of 4 threads (a
shared virtual machine, Linux), release builds, runs alternated. Medians [lowest–highest]:

| Rows | Build | Time | Processor time | Peak memory |
|---:|---|---:|---:|---:|
| 10 M (7 runs) | Before | 3.49 s [3.33–3.75] | 7.9 s | 1,224 MB |
| 10 M (7 runs) | After | 2.38 s [2.20–2.44] (×1.5) | 6.1 s | 1,016 MB |
| 1 M (9 runs) | Before | 0.44 s [0.41–0.49] | 0.97 s | 355 MB |
| 1 M (9 runs) | After | 0.36 s [0.32–0.39] (×1.2) | 0.86 s | 325 MB |

- **Same bytes.** Of the 140 files of the backup, 136 are the same in both; the others hold times and
  random ids (`metadata.sqlitedb`, the database's XML, its key, the log). The metadata's
  rows differ only there too.
- **What changed** is in [G262](gaps-done.md#g262-a-large-import-waits-for-its-widest-column-2026-12-23-closed-2027-01-01), with what
  is left.

### Files unlike the bench's (2026-12-24)

Every figure above is for one table, `Ventes`, whose columns are short numbers and dates of few
distinct values. Five others, made for this measure and unlike it, by a script outside the repository
(random values, fixed seeds; CSV and Parquet files of the same rows, Snappy, row groups of 1,048,576
rows, a dictionary per column then plain pages once it is over 1 MiB):

| Table | Rows | What it holds |
|---|---:|---|
| `orders` | 4 M | rows in no order: a key, e-mail addresses (667,000 distinct), six states, dates with a time (3.9 M), amounts, a rate 70 % blank, comments of 6 to 14 words 60 % blank |
| `sensors` | 5 M | a growing key, 100,000 codes, two measures of 16 to 17 digits (all distinct, one with exponents), a whole number with blanks, a truth value |
| `keys` | 4 M | a counter, whole numbers of 19 digits and references `87f50247-041e` (all distinct), postcodes, prices |
| `french` | 4 M | `;`, quotes, decimal commas, `31/12/2024`, 200,000 customers, a rate 20 % blank |
| `wide` | 0.6 M | 60 columns of every type, a third of them 90 to 95 % blank |

A shared cloud machine of 4 threads (Linux, release build), before and after G262's changes of that day,
runs in turn, nothing else running. Loading alone (`load_bench query`), median of five [range], every value the same in
its place:

| File | 4 threads, before | after | 1 thread, before | after | Peak memory, 4 threads |
|---|---:|---:|---:|---:|---:|
| `Ventes`, CSV, 10 M rows | 0.23 s [0.23–0.24] | 0.23 s [0.22–0.23] | 0.82 s | 0.82 s | 505 → 506 MB |
| `Ventes`, Parquet (15 runs on 4 threads) | 0.14 s [0.13–0.16] | 0.14 s [0.13–0.16] | 0.43 s | 0.41 s | 364 → 366 MB |
| `orders`, CSV | 0.68 s [0.64–0.76] | 0.40 s [0.38–0.46] (×1.7) | 2.32 s | 1.22 s | 676 → 524 MB |
| `orders`, Parquet | 3.31 s [3.16–3.37] | 0.94 s [0.90–0.97] (×3.5) | 4.20 s | 1.38 s | 773 → 545 MB |
| `sensors`, CSV | 2.02 s [1.98–2.04] | 0.37 s [0.36–0.41] (×5.5) | 8.01 s | 1.63 s | 504 → 338 MB |
| `sensors`, Parquet | 1.39 s [1.32–1.41] | 0.33 s [0.31–0.35] (×4.2) | 2.46 s | 0.60 s | 487 → 364 MB |
| `keys`, CSV | 0.67 s [0.66–0.69] | 0.15 s [0.14–0.16] (×4.6) | 2.50 s | 0.46 s | 418 → 282 MB |
| `keys`, Parquet | 0.82 s [0.79–0.84] | 0.28 s [0.27–0.30] (×3.0) | 1.61 s | 0.50 s | 659 → 376 MB |
| `french`, CSV | 0.48 s [0.46–0.54] | 0.39 s [0.38–0.41] (×1.2) | 1.66 s | 1.31 s | 425 → 291 MB |
| `french`, Parquet | 0.87 s [0.82–0.95] | 0.30 s [0.28–0.31] (×2.9) | 1.71 s | 0.59 s | 317 → 275 MB |
| `wide`, CSV | 0.47 s [0.46–0.54] | 0.25 s [0.24–0.26] (×1.8) | 1.63 s | 0.86 s | 327 → 305 MB |
| `wide`, Parquet | 0.19 s [0.18–0.21] | 0.16 s [0.15–0.17] (×1.1) | 0.35 s | 0.34 s | 256 → 258 MB |

A type step over the Parquet file that names the types it gives already, as Power Query's detected types
do (and `Montant` as a currency), same machine, 4 threads, five runs: `Ventes` 4.30 → 0.17 s, `sensors` 2.17 → 0.30 s, `orders`
2.87 → 0.93 s.

The whole refresh of a PBIX from the same files (`refresh_bench`), from the file read to the file written
and checked, same machine, 4 threads, engines built alike, runs in turn, median of five (eleven for
`Ventes`). The tables' files are the same byte for byte in every case.

| File | Total, before | after | Loading | Encoding, compressing | Peak memory |
|---|---:|---:|---:|---:|---:|
| `Ventes`, CSV | 2.07 s | 2.06 s (×1.0) | 0.63 → 0.62 s | 0.98 → 0.98 s | 1,514 → 1,525 MB |
| `Ventes`, Parquet | 1.83 s | 1.83 s (×1.0) | 0.35 → 0.37 s | 1.01 → 1.00 s | 1,595 → 1,593 MB |
| `orders`, CSV | 7.59 s | 5.59 s (×1.4) | 2.56 → 1.24 s | 4.03 → 3.34 s | 2,728 → 2,775 MB |
| `orders`, Parquet | 8.40 s | 5.39 s (×1.6) | 3.48 → 1.12 s | 3.94 → 3.25 s | 3,161 → 2,799 MB |
| `sensors`, CSV | 9.67 s | 5.52 s (×1.8) | 3.56 → 1.23 s | 4.86 → 3.02 s | 2,958 → 2,917 MB |
| `sensors`, Parquet | 7.93 s | 5.34 s (×1.5) | 1.66 → 0.90 s | 5.00 → 3.13 s | 3,310 → 2,940 MB |
| `keys`, CSV | 14.52 s | 6.01 s (×2.4) | 2.16 → 1.03 s | 11.12 → 3.92 s | 3,402 → 3,347 MB |
| `keys`, Parquet | 14.01 s | 6.31 s (×2.2) | 2.04 → 0.96 s | 10.94 → 3.97 s | 3,520 → 3,274 MB |
| `french`, CSV | 1.82 s | 1.28 s (×1.4) | 1.04 → 0.52 s | 0.55 → 0.51 s | 780 → 730 MB |
| `french`, Parquet | 1.58 s | 1.11 s (×1.4) | 0.79 → 0.33 s | 0.55 → 0.52 s | 873 → 742 MB |
| `wide`, CSV | 2.96 s | 2.56 s (×1.2) | 1.01 → 0.81 s | 1.41 → 1.23 s | 1,953 → 1,883 MB |
| `wide`, Parquet | 2.29 s | 2.11 s (×1.1) | 0.35 → 0.34 s | 1.44 → 1.25 s | 1,863 → 1,891 MB |

The peak moves by up to 12 % from one run to the next. Measured apart, nine runs of each in turn, it is a little
higher on two of three files: `orders` from CSV 2,647 MB [2,540–2,776] → 2,756 [2,580–2,863], `Ventes` from CSV
1,494 [1,473–1,589] → 1,536 [1,477–1,577], `wide` from Parquet 1,919 [1,839–2,066] → 1,876 [1,760–1,962]. Most of
it is freed memory that the allocator keeps for each thread: held to two arenas (`MALLOC_ARENA_MAX=2`, seven
runs), `orders` takes 2,199 → 2,226 MB and `Ventes` 1,160 → 1,175.

- **Where the time went.** In the files: a text of its own for each row of a column of many texts, looked
  up twice; the evaluator's conversion for each number of more than 15 digits, each time of day and
  each date in a culture's form; in Parquet, an M value and a cell for each timestamp, truth value
  and text of a column whose dictionary was full. In the encoder: a hash table of values already known to be distinct,
  and texts sorted by comparing whole keys on one thread, 5 s for the 4 M references.
- **What changed** is in [G262](gaps-done.md#g262-a-large-import-waits-for-its-widest-column-2026-12-23-closed-2027-01-01).
- **Tried, not kept.** Numbers that are mostly distinct in an index half the size: 10 % off loading
  two of the tables, 3 to 4 % off the whole.

## PBIX refresh (2026-11-06)

`bicraft-cli refresh X.pbix --data-root DIR [--table T]` (`model.refresh` on a PBIX, M11.18) on the
engine bench's star schema (`engine-bench gen --rows N`: `Ventes` N rows from a CSV file,
`Produit` 1,000, `Magasin` 200, `Calendrier` 1,826; three relationships), its PBIX built by
BIcraft (`bicraft-cli run --file build.json`). Each run is a fresh process (wall time from process
start, peak working set sampled every 50 ms), release build, medians of 3, on the machine of the
engine bench below, with other agents' builds running (measured, but not under the bench-quiet
lock). Every run reopens its output with BIcraft's reader before replacing the file.

| Rows | Run | Time | Peak memory | Against |
|---:|---|---:|---:|---|
| 1 M | build the PBIX from the CSV files (`bicraft-cli run`) | 1.21 s | 316 MB | baseline |
| 1 M | refresh every table | 1.09 s | 353 MB | ×1.1 faster than building it |
| 1 M | refresh `Produit` only | 0.29 s | 196 MB | ×3.8 faster than every table |
| 1 M | the same data refreshed as a PBIP project (BIcraft's own snapshot) | 4.42 s | 548 MB | the PBIX refresh is ×4.1 faster |
| 10 M | build the PBIX | 12.2 s | 2.21 GB | baseline |
| 10 M | refresh every table | 10.2 s | 2.53 GB | ×1.2 faster than building it |
| 10 M | refresh `Produit` only | 0.97 s | 0.69 GB | ×10.5 faster than every table |
| 10 M | the same data refreshed as a PBIP project | 47.4 s | 5.17 GB | the PBIX refresh is ×4.6 faster, at half the memory |

- **Where the time goes** (10 M, `phases_ms`): the M load 1.5 s, the VertiPaq encoding of the
  four tables 8.2 s, writing the package and reopening it 0.35 s.
- **Where the memory goes.** The refreshed table's rows, held as `CellValue`s while they are
  encoded (60 M cells at 10 M rows), plus the encoder's data ids and the decompressed backup. A
  refresh of a dimension never decodes the fact table: 0.69 GB at 10 M is the backup and the
  package. Under `BICRAFT_MEMORY_LIMIT` these are reserved first and a refresh that does not
  fit is refused before anything is written; streaming the rows into the encoder (no full
  `CellValue` table) is the next step for larger tables (done on 2026-12-01, next section).
- Not measured: a PBIX whose `DataModel` the Analysis Services engine wrote (the bench's
  Desktop-refreshed files point at CSV files outside the scratch folder, and
  `sources.rebase` refuses a PBIX with stored rows).

### Text columns made canonical once (2026-12-22)

G236, on the engine bench's `bigdim` file (10 M sales in three files, 2 M customers whose name is
unique), release builds without and with the change, three alternating pairs of fresh processes
(five sessions for the relationship checks), other builds running on the machine. The 220 storage
files written are the same byte for byte in both; the metadata differs in its times only.

| Run | Before | After | Processor load at the start |
|---|---:|---:|---|
| Refresh `Client` only | 46.6 to 54.4 s | 22.3 to 29.0 s | 26 to 76 % |
| Refresh every table (`--full`) | 37.2 to 41.6 s | 26.1 to 35.0 s | 27 to 85 % |
| `relationship.add` to the whole-number key of `Client` | 1.50 to 1.58 s | 0.41 to 0.48 s | 3 to 42 % |
| `relationship.add` to the text name of `Client` | 2.32 to 2.40 s | 1.72 to 1.85 s | 3 to 42 % |

The relationship checks gain mostly from the keys compared without being formatted as text.
Reading the distinct values instead of the rows was timed apart, both builds with the new keys (ten
alternating pairs): the text name took 1.80 to 1.91 s instead of 1.94 to 2.11 s, the whole-number
key 0.40 to 0.63 s instead of 0.44 to 0.51 s, within the noise.

## Tables over 16.7 M rows (2026-12-01)

G50: a structural save or a PBIX refresh wrote at most 16,777,216 rows a table, and held one
`CellValue` per cell while encoding. The row cap is now the format's, 1,999,999,997 rows, and a
CSV source read by the fast path is handed over region by region, each column kept coded (its
distinct values and a 4-byte code a row) until it is encoded. The engine bench's star schema at
30 M rows (`Ventes` from a 1.07 GB CSV file), release builds, one run each in a fresh process
(peak working set sampled every 50 ms), before (the cap lifted, one value a cell) and after.
The machine was shared with other agents' builds (measured, not under the bench-quiet lock):
the times are noisy, the peaks less so.

| 30 M rows | Before | After |
|---|---:|---:|
| build the PBIX (`bicraft-cli run`): time, peak memory | 47.9 s, 6.49 GB | 58.1 s, 3.20 GB |
| refresh every table: time, peak memory | 59.2 s, 7.55 GB | 41.9 s, 4.26 GB |
| refresh phases: load, encode, write and verify | 4.9, 52.3, 1.6 s | 24.6, 16.0, 0.96 s |

- **Memory** at about half (measured). Loading takes longer: each cell is looked up among its
  column's distinct values as it is read, work the encoder did before; the encoder then works
  once per distinct value. The refresh is faster overall, the build 10 s slower (one run each).
- Both files read back with the same row count (30,000,000), sums, distinct counts and latest
  date (`bicraft-cli dax-query`).
- **100 M rows.** `engine-bench gen --rows 100000000` (3.4 GB of CSV), then
  `bicraft-cli run --file build.json` under `BICRAFT_MEMORY_LIMIT=12G`: 182 s, peak 10.69 GB,
  a 1.05 GB PBIX (measured). Before, the import was refused (more than 16,777,216 rows); at one
  value a cell, `Ventes`' cells alone would take about 14 GB (estimated: 600 M cells of 24 B).
  On the way, the M step budget (500 M steps, sized for the evaluator's default 10 M rows)
  refused the load near 100 M rows: a structural save's loads now get the same budget per row up
  to their row cap, and the time limit (120 s) still bounds a runaway query.
- **The bench queries on that file**, one run (`engine-bench bicraft --report`: the bench report
  applied, aggregations off, cold median of 3, warm median of 5, a fresh process per query for
  the start), same shared machine. The data was encoded by BIcraft (the milestones below read
  files refreshed by the reference engine), and the answers were not compared with reference
  results (none is kept at 100 M); `COUNTROWS(Ventes)` is 100,000,000.

| 100 M rows | `file.open` | Start (median) | Cold (median) | Warm (median) | Peak memory |
|---|---:|---:|---:|---:|---:|
| BIcraft-encoded `bench.pbix` | 0.48 s | 0.63 s | 34.6 ms | 0.61 ms | 4.71 GB |

  Slowest: Q17 (one group per customer, `TOPN 501`) 1,075 ms cold, 327 ms warm; Q07 428 ms
  cold; Q18 176 ms cold; Q05 52.1 ms cold, 6.0 ms warm. The other cold times are 1.7–69 ms.

## Recent features (2026-12-02)

`cargo xtask bench recent` times features that had functional tests only: the Navigator, refresh
per source (CSV, Parquet, Excel, JSON, PostgreSQL, MySQL), the Power Query editor's step
preview and full column profile, DirectQuery reads from PostgreSQL, PDF and data export, a
slicer change and the desktop app's start (`xtask/src/bench/recent.rs`).

```text
cargo run --release -p xtask --features bench -- bench recent gen --rows 1000000 --out DIR
cargo run --release -p xtask --features bench -- bench recent run --data DIR \
    [--pg HOST:PORT/DB] [--mysql HOST:PORT/DB] [--app RELEASE_DIR] [--runs 5] [--filter TEXT]
```

- **Data.** The engine bench's star schema (`Ventes` N rows, `Produit` 1,000, `Magasin` 200,
  seeded), plus `Ventes.parquet` (BIcraft's own Parquet writer: uncompressed, pages of 65,536
  rows, a `DATE`, `INT32` keys, a `DECIMAL(18, 2)`), `Ventes.json` and `Ventes.xlsx` (1 M rows
  only: a worksheet holds 1,048,575), and the same `Ventes` and `Produit` loaded into
  PostgreSQL 18 and MySQL 8.4 (`postgres.sql`, `mysql.sql`).
- **Method.** Each case runs in a fresh process through `Session::execute`, as the CLI, the MCP
  server and the app do: one untimed warm-up, then 5 timed runs at 1 M rows and 3 at 10 M;
  the median, with the fastest and slowest run. Only the command is timed, not its setup. Peak
  is the process's peak working set. Each case started only when no build ran and the
  machine's CPU load stayed under 15 % for 10 s (measured on 2026-12-02 in the evening, no other
  agent working). Since 2026-12-08 a refresh case refreshes with `full: true`, and a case fails
  when its timed runs skip the warm-up's work (*After G139 (2026-12-07)*). Since 2026-12-08 the
  bench itself waits for that quiet machine before each case (`--quiet-wait`, 30 minutes at
  most) and marks a case that ran beside a build `BUSY MACHINE` (*DirectQuery on a busy
  machine (2026-12-08)*).
- **Machine.** The laptop of [Machine](#machine) (20 threads), Windows 11, release build
  (rustc 1.99.0). The databases run in WSL2 (Ubuntu) on the same machine and are reached over
  loopback with TLS; their timings include the server's work.

| Case | What is timed | 1 M rows: median (min–max) | Peak | 10 M rows: median (min–max) | Peak |
|---|---|---:|---:|---:|---:|
| `navigate.csv` | `source.navigate` of `Ventes.csv` | 64.7 ms (60.9–87.5 ms) | 0.07 GB | refused (file over 256 MB, G135) | |
| `navigate.excel` | `source.navigate` of `Ventes.xlsx` | 15.15 s (14.92–15.51 s) | 0.63 GB | | |
| `navigate.pg` | `source.navigate` of the database | 56.4 ms (54.6–60.5 ms) | 0.01 GB | 58.7 ms (57.1–65.0 ms) | 0.01 GB |
| `navigate.mysql` | the same, MySQL | 7.6 ms (6.5–8.0 ms) | 0.01 GB | 7.8 ms (7.4–8.4 ms) | 0.01 GB |
| `preview.pg` | `query.preview` of `public.ventes` | 72.8 ms (64.1–73.3 ms) | 0.01 GB | 66.4 ms (63.6–67.4 ms) | 0.01 GB |
| `refresh.csv` | `model.refresh` of `Ventes` | 0.72 s (0.71–0.87 s) | 0.26 GB | 7.52 s (7.24–7.52 s) | 1.27 GB |
| `refresh.parquet` | the same, from `Ventes.parquet` | 1.73 s (1.67–1.89 s) | 0.43 GB | refused (file over 256 MB, G135) | |
| `refresh.excel` | the same, from `Ventes.xlsx` | 6.99 s (6.87–7.02 s) | 0.66 GB | | |
| `refresh.json` | the same, from `Ventes.json` | 5.13 s (5.07–5.16 s) | 1.04 GB | | |
| `refresh.pg` | the same, from PostgreSQL | 2.92 s (2.73–3.18 s) | 0.38 GB | 28.03 s (27.93–28.48 s) | 4.71 GB |
| `refresh.mysql` | the same, from MySQL | 2.35 s (2.31–2.45 s) | 0.38 GB | 23.27 s (22.99–23.49 s) | 3.68 GB |
| `dq.pg.grouped` | a DirectQuery table visual, `SUM` sent as a `GROUP BY` | 0.70 s (0.70–0.71 s) | 0.03 GB | 1.58 s (1.57–1.61 s) | 0.03 GB |
| `dq.pg.rows` | the same with `SUMX`: the fact's rows read back | 2.47 s (2.32–2.51 s) | 0.31 GB | 22.15 s (21.74–22.37 s) | 2.71 GB |
| `editor.csv.first` | `query.edit_step`, then the preview of the first step | 29.7 ms (28.9–34.8 ms) | 0.07 GB | refused (more than 10,000,000 rows, G135) | |
| `editor.csv.middle` | the same, the edited filter step | 52.3 ms (50.1–81.4 ms) | 0.08 GB | refused (G135) | |
| `editor.csv.last` | the same, the last step (after a sort) | 5.08 s (5.01–5.18 s) | 1.28 GB | refused (G135) | |
| `editor.pg.first` | the same on PostgreSQL, first step | 114.6 ms (113.6–121.6 ms) | 0.01 GB | 118.3 ms (116.2–124.8 ms) | 0.01 GB |
| `editor.pg.middle` | the edited filter step | 65.2 ms (62.4–67.3 ms) | 0.01 GB | 63.2 ms (60.2–63.4 ms) | 0.01 GB |
| `editor.pg.last` | the last step (after a sort) | 6.72 s (6.56–7.33 s) | 0.55 GB | 74.96 s (73.99–87.28 s) | 5.64 GB |
| `profile.csv` | `query.profile {full: true}` of the typed step | 4.63 s (4.59–4.80 s) | 0.73 GB | refused (file over 256 MB, G135) | |
| `profile.pg` | the same on PostgreSQL | 3.18 s (3.09–3.25 s) | 0.34 GB | 33.85 s (33.84–34.37 s) | 3.36 GB |
| `export.pdf` | `report.export_pdf`, 10 pages × 8 visuals, cold | 0.85 s (0.84–0.93 s) | 0.23 GB | 0.94 s (0.90–0.94 s) | 1.63 GB |
| `export.data.csv` | `visual.export_data` of a table of every `Ventes` column (30,000 rows written), cold | 2.04 s (1.92–2.18 s) | 0.35 GB | refused (more than 20,000 combinations, G142) | |
| `export.data.xlsx` | the same to XLSX (150,000 rows written) | 3.08 s (2.98–3.32 s) | 0.35 GB | refused (G142) | |
| `interact.slicer` | a slicer change and the 7 visuals of the page recomputed | 9.5 ms (9.0–10.1 ms) | 0.22 GB | 19.4 ms (19.1–19.7 ms) | 1.63 GB |
| `startup.empty` | the desktop app's first frame | 1.44 s (1.39–1.57 s) | idle: 276 MB private | | |
| `startup.pbix` | the app opening the 1 M-row `bench.pbix`, its page drawn with data | 1.75 s (1.71–1.77 s) | idle: 363 MB private | | |

Every number is measured. The PostgreSQL rows are after the fix below (the other PostgreSQL
cases did not move beyond the run-to-run spread). The refresh's phases (`phases_ms`, 1 M rows):
the load takes 0.28 s from CSV, 1.24 s from Parquet, 6.44 s from Excel, 4.66 s from JSON,
2.59 s from PostgreSQL and 1.97 s from MySQL; the VertiPaq encoding 0.34–0.39 s and writing the
package 0.05–0.08 s in every case. At 10 M rows the load takes 4.4 s from CSV, 25.1 s from
PostgreSQL and 20.0 s from MySQL.

**Fixed on the way.** PostgreSQL extended queries sent `Execute` with a row count (the cap plus
one). PostgreSQL never plans a query in parallel when its portal may be suspended, so every
DirectQuery `GROUP BY` and every folded read ran in one server process. `Execute` now asks for
every row and BIcraft counts the cap itself (G141). `dq.pg.grouped` at 10 M rows went from
3.04 s (2.95–3.08 s) to 1.58 s (1.57–1.61 s), its server time from 2.5 s to 1.2 s; at 1 M rows
from 0.83 s to 0.70 s. The rows path (`dq.pg.rows`) and the refresh did not change: their time
is on BIcraft's side, decoding and holding the rows.

**After G142 and G138 (2026-12-03).** Indicative, not medians of the table above: 3 runs
each, another agent may have been building at the same time. `visual.export_data` of a table of columns only
now keeps the first rows in the visual's order while the rows stream by instead of grouping
every row (G142): `export.data.csv` 0.28 s (0.27–0.29 s) and `export.data.xlsx` 1.72 s
(1.68–1.73 s) at 1 M rows; at 10 M rows, refused before, 0.92 s (0.82–0.97 s) and 2.29 s
(2.18–2.37 s), peak 1.66 GB (the model's columns). Writing the 150,000 XLSX rows is most of the
XLSX time.
`navigate.excel` (G138): 2.86 s (2.68–3.28 s), peak 0.30 GB, against 15.15 s and 0.63 GB: the
Navigator looks at two rows of each sheet to list the workbook and reads the item's first rows to
detect its types; what is left is reading and inflating the whole package three times and
scanning the sheet twice for its used range.

**After G139 and G141 (2026-12-03).** Indicative, not medians of the table above: 3 runs each at
10 M rows, other agents were building at the same time (the CSV refresh took 9.50 s, against
7.52 s in the table). Same conditions before the change, 1 run: `dq.pg.rows` 29.06 s and
2.78 GB, `refresh.pg` 35.78 s and 3.67 GB, `refresh.mysql` 30.60 s and 3.66 GB, `refresh.csv`
10.81 s.

| Case | Median (range) | Peak | Load phase |
|---|---:|---:|---:|
| `dq.pg.rows` | 8.25 s (7.97–8.50 s) | 0.80 GB | |
| `refresh.pg` | 21.25 s (20.30–21.78 s) | 1.27 GB | 17.6 s |
| `refresh.mysql` | 21.61 s (19.72–23.82 s) | 1.28 GB | 17.7 s |
| `refresh.csv` (reference) | 9.50 s (9.46–9.60 s) | 1.29 GB | 5.6 s |

A DirectQuery visual answered from the rows now reads only the columns it needs (the fact's
`SELECT` names 3 of its 6 columns) and the rows stream from the source into the table (G141); a
refresh from a database streams the rows into the coded columns chunk by chunk, plain values
converted without an M value (G139). The refresh's peak is now the CSV one; the time left is
decoding each wire value.

**After G141, iterators sent (2026-12-03).** A `SUMX`, `AVERAGEX`, `MINX`, `MAXX` or `COUNTX`
over a product of the fact's columns (`SUMX(Ventes, Ventes[Quantite] * Ventes[Montant])`) is now
sent in the `GROUP BY` as `SUM(CAST("Quantite" AS bigint) * "Montant")`, and a `SUMX` of one
column as a `SUM`, so the visual of `dq.pg.rows` no longer reads rows back. The bench's
PostgreSQL role was not available to this session (`BICRAFT_POSTGRESQL_USER` / `_PASSWORD`
unset), so the statements were timed in `psql` as the `postgres` user on `bench_10m` (10 M rows,
8.0 M after `Quantite >= 3`), 3 runs each, indicative (`\timing`, output to `/dev/null`): the
rows statement the visual sent before, `SELECT "ProduitKey", "Quantite", "Montant" … WHERE
"Quantite" >= 3`, 2.15–2.41 s on the server and client alone, before BIcraft decodes 8.0 M rows
(8.25 s in all above); the grouped statement with the product, 1.43–1.55 s; the same with
`SUM("Montant")`, 1.11–1.29 s (`dq.pg.grouped`'s statement, 1.58 s in all). The bench now has
`dq.pg.sumx` (the product) and keeps `dq.pg.rows` on a measure that is still not sent
(`SUMX(Ventes, IF(Ventes[Quantite] >= 0, Ventes[Montant]))`); both were run through
BIcraft on 2026-12-08 (below). Since 2026-12-09 an `IF` of a comparison is sent too, so `dq.pg.rows` uses
`SUMX(Ventes, IF(NOT ISBLANK(Ventes[Quantite]), Ventes[Montant]))`, the same value under the
visual's `Quantite >= 3` filter, still read from the rows (not run since).

**After G141, row expressions sent (2026-12-08).** An iterator over a sum, difference,
negation or constant of the fact's columns, a `RELATED` column of a many-to-one dimension of the
same connection, or `FILTER(fact, …)` of comparisons, `IN` lists and `&&` is now sent in the
`GROUP BY` to PostgreSQL and MySQL (the condition as `CASE WHEN … THEN … END` inside the
aggregate). The bench's measures are not among the new shapes, so their statements did not
change: the run checks that nothing slowed down. Through BIcraft with the bench role on
`bench_10m` (10 M rows), 3 runs, medians, indicative, on the commit before the change and after:

| Case | Before | After | Peak (after) |
|---|---:|---:|---:|
| `dq.pg.grouped` | 20.18 s (20.16–20.33 s) | 20.17 s (20.07–20.21 s) | 35 MB |
| `dq.pg.sumx` | 20.52 s (20.52–20.62 s) | 20.49 s (20.41–20.56 s) | 48 MB |
| `dq.pg.rows` | 12.44 s (12.36–12.48 s) | 12.99 s (12.81–13.06 s) | 812 MB |

The grouped visuals take about 20 s here against 1.58 s on 2026-12-02: their statement reported
5.4–5.7 s and the rest is not explained yet (G141, Left); the rows case reads its dimension's
1,000 rows in 2.1 s.

### Budgets

The targets BIcraft sets itself for these cases: a person waits at the screen, so a common
step stays within a second or two at 1 M rows and within seconds at 10 M. Status: **met**,
**over** (slower than the target), **refused** (the case does not run at that size), as measured in early December
2026: G135, G136, G140 and G142 are closed since, and the sections below have the later figures.

| Case | Target | Measured | Status | Gap |
|---|---:|---:|---|---|
| Navigator, a local file, 1 M rows | 1 s | CSV 0.06 s, Excel 15.2 s (2026-12-03, indicative: 0.57 s) | met (since G138) | |
| Navigator, a database | 0.5 s | 0.06 s (PostgreSQL), 0.01 s (MySQL) | met | |
| Navigator, editor and profile on a 10 M-row CSV (348 MB) | runs | refused | refused | G135 |
| Refresh 1 M rows from a file | 2 s | CSV 0.72 s, Parquet 1.73 s, JSON 5.13 s, Excel 6.99 s (2026-12-03, indicative: JSON 0.98 s, Excel 1.32 s) | met (since G137) | |
| Refresh from Parquet, against CSV at the same size | no slower | ×2.4 slower (its load ×4.4) | over | G136 |
| Refresh 10 M rows from Parquet (288 MB) | runs | refused | refused | G135 |
| Refresh 10 M rows from a database | 15 s, 2 GB | PostgreSQL 28.0 s 4.71 GB, MySQL 23.3 s 3.68 GB (2026-12-07, indicative: 11.0 s and 12.8 s, 1.27 GB) | met (since G139) | |
| Editor step preview (first or edited step) | 0.5 s | 0.03–0.12 s | met | |
| Editor last-step preview after a sort, 1 M rows | 1 s | CSV 5.08 s, PostgreSQL 6.72 s (2026-12-06, indicative: CSV 4.36 s, 177 MB) | over | G140 |
| Editor last-step preview after a sort, 10 M rows | 5 s | PostgreSQL 75.0 s, 5.64 GB (2026-12-06, indicative: CSV 44.9 s, 173 MB) | over | G140 |
| Full column profile, 1 M / 10 M rows | 2 s / 15 s | 3.18–4.63 s / 33.9 s (a database query streams since 2026-12-06) | over | G140 |
| DirectQuery visual grouped at the source, 10 M rows | 2 s | 1.58 s (2026-12-08, indicative: 1.16 s, connections reused) | met (since the fix) | |
| DirectQuery visual with its rows read back, 10 M rows | 5 s | 22.2 s, 2.71 GB (2026-12-03, indicative: 8.25 s, 0.80 GB; 2026-12-08: 12.99 s, 0.81 GB, then 4.17 s, 0.24 GB with the rows coded as they stream; a `SUMX` of a product is grouped at the source since 2026-12-03, of sums, `RELATED` columns and `FILTER` conditions since 2026-12-08) | met (since 2026-12-08) | G141 |
| Export data (30,000 rows) of a 1 M-row table | 1 s | CSV 2.04 s, XLSX 3.08 s (2026-12-03, indicative: CSV 0.28 s, XLSX 1.72 s; with a measure 0.20 s; an iterator and a filtered `CALCULATE` 0.27 s, XLSX 1.57 s on 2026-12-07; an `IF` over aggregates and `RELATED` in an iterator 0.18 s on 2026-12-08) | over | G142 |
| Export data of a 10 M-row table | runs | refused (2026-12-03, indicative: CSV 0.92 s; with a measure 1.08 s; an iterator and a filtered `CALCULATE` 0.71 s, XLSX 2.70 s on 2026-12-07; an `IF` over aggregates and `RELATED` in an iterator 0.88 s on 2026-12-08) | refused | G142 |
| PDF export, 10 pages | 2 s | 0.85 s (1 M), 0.94 s (10 M) | met | |
| Slicer change, a page of 7 visuals | 100 ms | 9.5 ms (1 M), 19.4 ms (10 M) | met | |
| BIcraft's app (`bicraft`), first frame / a 1 M-row file drawn | 1.5 s / 2 s | 1.44 s / 1.75 s | met | |

### After G135 (2026-12-03)

Indicative only: measured on 2026-12-03 with another agent's builds on the same machine, 3 runs
at 10 M rows and 5 at 1 M, not the quiet runs of the table above (whose medians stay as they
were). The cases the table marked refused for G135 now run:

| Case | 1 M rows: median | Peak | 10 M rows: median (min–max) | Peak |
|---|---:|---:|---:|---:|
| `navigate.csv` | | | 3.7 ms (2.8–3.7 ms) | 0.01 GB |
| `editor.csv.first` | | | 4.1 ms (3.8–4.6 ms) | 0.01 GB |
| `editor.csv.middle` | | | 36.7 ms (36.6–39.3 ms) | 0.01 GB |
| `editor.csv.last` | | | refused (file over 256 MB; G140) | |
| `profile.csv` | 0.39 s (0.38–0.41 s) | 0.23 GB | 4.97 s (4.76–4.97 s) | 0.47 GB |
| `refresh.parquet` | 1.36 s (1.33–1.41 s), load 0.85 s | 0.25 GB | 13.50 s (13.34–14.28 s), load 9.8 s | 1.28 GB |

The Navigator and the editor's first steps read only the start of the file; the full profile
counts the rows as the fast CSV path streams them (none held); a Parquet refresh takes the new
Parquet fast path, row group by row group (G136 stays open: its load is still about ×3 the
CSV one's). `refresh.csv` in the same session: 0.77 s at 1 M rows (load 0.31 s).

### After G140: a sort over a CSV file (2026-12-06)

Indicative only: 5 runs at 1 M rows and 3 at 10 M on 2026-12-06, with other agents' builds on
the machine throughout (rustc processes, loads of 17–65%; an AMD Ryzen AI 9 365, 10 cores,
31.1 GB, Windows 11), not the quiet runs of the table above, whose medians stay as they were.
The editor's query (`editor_query`: the six `Ventes` columns typed, a filter, an added column
and a sort) now reads the CSV file in regions for its first 1,001 rows after the sort, instead
of reading the whole file into M values ([formats/data-sources.md](../formats/data-sources.md),
*First rows only*):

| Case | Rows | Median (min–max) | Peak | Before |
|---|---:|---:|---:|---:|
| `editor.csv.last` | 1 M | 4.36 s (4.17–4.60 s) | 177 MB | 4.66 s, 0.91 GB (2026-12-03); 5.08 s, 1.28 GB before G140 |
| `editor.csv.last` | 10 M (348 MB) | 44.87 s (41.92–45.60 s) | 173 MB | refused (the file was over the 256 MB cap) |

The time is the M work itself (parsing, typing, filtering and adding the column for every row,
then the sort keys); what changed is that nothing but the first rows and one region is held, and
that the 10 M-row file runs at all. `editor.csv.first` 4.8 ms and `editor.csv.middle` 45.2 ms in
the same session. A database query's full profile was not rerun through BIcraft (the bench
role's credentials were not available); `profile.csv` is unchanged by this change.

### After G140 (2026-12-03)

Indicative only: 5 runs at 1 M rows on 2026-12-03 with other agents working on the machine; the
medians of the table above stay as they were. `editor.csv.last`: 4.66 s (4.41–4.84 s), peak
0.91 GB, against 5.08 s and 1.28 GB: the sort keeps its first 1,001 rows in a bounded heap and
the added column is computed for those rows only, but the CSV file is still read, typed and
filtered in M values. `editor.pg.last` was not rerun through BIcraft (the bench role's
credentials were not at hand): its query is now one `SELECT … WHERE "Quantite" >= 3 ORDER BY
"Montant" DESC NULLS LAST LIMIT 1001`, which PostgreSQL runs in 0.07 s at 1 M rows and
0.37–0.67 s at 10 M (`psql` timing, 2 runs each), where the whole table came back before
(5.64 GB at 10 M rows).

### After G137 (2026-12-03)

Indicative only: 3 runs at 1 M rows on 2026-12-03 with other agents' builds on the machine; the
medians of the table above stay as they were. The Navigator's Excel and JSON queries now take
fast paths that read the file without an M value per cell:

| Case | Median (min–max) | Load | Peak | Before (table above) |
|---|---:|---:|---:|---:|
| `refresh.excel` | 2.05 s (2.03–2.18 s) | 1.62 s | 0.41 GB | 6.99 s, 0.66 GB |
| `refresh.json` | 0.98 s (0.97–1.05 s) | 0.62 s | 0.38 GB | 5.13 s, 1.04 GB |

`refresh.csv` in an earlier run of the same session: 0.83 s (load 0.30 s). What is left for
Excel is inflating the sheet part and walking its XML (G137).

### After G137 and G138: streams (2026-12-03)

Indicative only: measured on 2026-12-03 with other agents' builds on the machine, the medians of
the table above stay as they were. A workbook file's worksheet now stays in the file: it is
inflated only as far as it is read, and a sheet read to its end is cut into pieces walked on
several threads ([formats/data-sources.md](../formats/data-sources.md), *Workbook files read as
streams*). `refresh.csv` and `refresh.json` in the same session (5 runs): 0.81 s (load 0.35 s) and
1.20 s (load 0.75 s), against 0.72 s and 0.98 s in quieter runs.

| Case | Median (min–max) | Load | Peak | Before |
|---|---:|---:|---:|---:|
| `refresh.excel` (5 runs) | 1.32 s (1.28–1.36 s) | 0.87 s | 0.25 GB | 2.05 s, load 1.62 s, 0.41 GB (*After G137*); 2.30 s, load 1.75 s in this session with the sheet streamed on one thread |
| `navigate.excel`, a fresh process (4 runs) | 0.57 s (0.56–0.60 s) | | 0.03 GB | 2.86 s, 0.30 GB (*After G142 and G138*) |
| `navigate.excel`, the used range kept (5 runs) | 5.5 ms (5.0–6.0 ms) | | | |

The bench times `navigate.excel` after a warm-up in the same process, which keeps the sheet's used
range: its median is the second case; the first is the warm-up of fresh processes, the
Navigator's first look at a file. Its listing and its second type-detection read inflate only the
start of the sheet; its first type-detection read scans the sheet once. Since 2026-12-08 the
bench runs each `navigate.excel` run in a fresh process, so it times the first case
(*After G139 (2026-12-07)*).

### After G142 measures (2026-12-03)

Indicative only: 3 runs each on 2026-12-03 with other agents' builds on the machine (before:
3 runs at 1 M rows, 1 run at 10 M). Two new cases, `visual.export_data` to CSV of a table visual
with a measure, cold: `export.data.measure` (`Ventes[Date]`, `Ventes[ClientKey]`, `[Total]` in the
visual's own order: about one group per fact row) and `export.data.measure_sorted`
(`Ventes[ClientKey]`, `[Total]`, sorted by `[Total]` descending: 100,000 groups at 1 M rows,
1,000,000 at 10 M). Both are over the general evaluator's 20,000 combinations, so the row-by-row
evaluator answers them.

| Case | 1 M rows: before | after | 10 M rows: before | after |
|---|---:|---:|---:|---:|
| `export.data.measure` | 3.98 s (3.90–4.47 s), 312 MB | 0.20 s (0.19–0.20 s), 228 MB | refused (more than 2,000,000 groups) | 1.08 s (1.05–1.18 s), 1.66 GB |
| `export.data.measure_sorted` | 0.23 s (0.23–0.24 s), 297 MB | 0.14 s (0.13–0.16 s), 228 MB | 1.73 s, 1.66 GB | 2.23 s (2.09–2.33 s), 1.66 GB |

The files written are byte for byte the same size as before where both ran. Sorted by its
columns, the export now aggregates the first groups only, read in the visual's order while the
rows stream by, and the general evaluator stops listing combinations at 20,001 instead of listing
them all before it refuses; sorted by the measure, every group is still aggregated (time grows
with the groups, the 10 M-row difference is within this session's spread), but only its key and
accumulators are kept, so the cap went from 2,000,000 to 8,000,000 groups. The 10 M-row peak is
the model's columns.

### After G142 iterators (2026-12-07)

Indicative only: 3 runs each on 2026-12-07, no other build running on the machine. A new case
exports a table visual whose measures the row-by-row evaluator now streams:
`export.data.measure_iterator` is `Ventes[Date]`, `Ventes[ClientKey]`, `[Total SUMX]`
(`SUMX(Ventes, Ventes[Quantite] * Ventes[Montant])`) and `[Total grosses]`
(`CALCULATE(SUM(Ventes[Montant]), Ventes[Quantite] >= 2)`, about one group per fact row) to CSV,
`export.data.measure_iterator_xlsx` the same to XLSX; both were refused at both sizes before.

| Case | 1 M rows: before | after (min–max) | 10 M rows: before | after (min–max) |
|---|---:|---:|---:|---:|
| `export.data.measure_iterator` (CSV) | refused (more than 20,000 combinations) | 0.27 s (0.26–0.29 s), 229 MB | refused (the measures need more work than the preview allows) | 0.71 s (0.70–0.71 s), 1.66 GB |
| `export.data.measure_iterator_xlsx` | refused | 1.57 s (1.46–1.64 s), 230 MB | refused | 2.70 s (2.66–2.76 s), 1.66 GB |

The files hold the 30,000 (CSV) and 150,000 (XLSX) rows and say `total_rows` null: about one
group per fact row, rows left out. The 10 M-row peak is the model's columns; the time is the
fact's Currency sums (`Montant`, a `DECIMAL(18, 2)`), the iterator's product and the filtered sum,
read in the same pass.

### After G142 conditions (2026-12-08)

Indicative only: 3 runs each on 2026-12-08; another agent's gate (`cargo xtask ci`) started
during the runs, at least the 10 M-row ones. A new case exports a table visual whose measures the
row-by-row evaluator now streams: `export.data.measure_conditions` is `Ventes[Date]`,
`Ventes[ClientKey]`, `[Prix moyen si]` (`IF([Total] > 100, [Total] / [Qte])`, a condition on a
group's aggregated values) and `[Total catalogue]` (`SUMX(Ventes, Ventes[Quantite] *
RELATED(Produit[PrixCatalogue]))`, each product key looked up once) to CSV, about one group per
fact row. Both measures were refused past the general evaluator's 20,000 combinations before
(not measured again: the tests
`an_export_with_conditions_or_related_values_past_the_grouping_caps_writes_its_first_rows` show
that refusal without the change).

| Case | 1 M rows (min–max) | 10 M rows (min–max) |
|---|---:|---:|
| `export.data.measure_conditions` (CSV) | 0.18 s (0.18–0.27 s), 229 MB | 0.88 s (0.87–0.96 s), 1.66 GB |

The files hold 30,000 rows and say `total_rows` null (rows left out). The 10 M-row peak is the
model's columns, as for `export.data.measure_iterator`.

### After G142 general evaluator (2026-12-08)

Indicative only: 3 runs each on 2026-12-08, no other build or bench running during the runs. A new
case exports a table visual whose measures only the general evaluator computes:
`export.data.measure_time` is `Ventes[Date]`, `Ventes[ClientKey]`, `[Total YTD]`
(`TOTALYTD([Total], Ventes[Date])`) and `[Total an passe]` (`CALCULATE([Total],
SAMEPERIODLASTYEAR(Ventes[Date]))`) to CSV, about one group per fact row. Both sizes were refused
before ("more than 20000 combinations of grouping values to evaluate"; at 10 M rows the first
export of a session ran out of the general evaluator's time while loading the columns). The
groups are now found in the visual's order while the rows stream by and only the first ones are
evaluated (G142).

| Case | 1 M rows (min–max) | 10 M rows (min–max) |
|---|---:|---:|
| `export.data.measure_time` (CSV) | 1.81 s (1.67–1.82 s), 311 MB | 1.93 s (1.83–2.04 s), 1.66 GB |

The files hold 30,000 rows and say `total_rows` null (rows left out). The 10 M-row warm-up, which
loads the columns, took 10.8 s. Before the two cache rules of the change (a group's own grouping
values recorded instead of scanned, the leading order column kept in a grouped scan's base), the
1 M-row case took 30.9 s (peak 1.37 GB): about one scan of the table per group.

### After G142 crossings and value sorts (2026-12-08)

Indicative only: 3 runs each on 2026-12-08. The 1 M-row runs and the 10 M-row runs of the two new
cases ran with no other build or bench; another agent's gate started during the 10 M-row
`export.data.measure_iterator_xlsx` runs. Two new cases export a table visual whose measure only
the general evaluator computes, both refused before:
`export.data.measure_time_crossed` is `Ventes[Date]`, `Produit[Produit]` and `[Total YTD]`
(grouping columns of two tables, crossed), `export.data.measure_time_sorted` is
`Ventes[ClientKey]`, `[Total]` and `[Total YTD]` sorted by `[Total]` descending (a value the
row-by-row evaluator computes), both to CSV. The XLSX cases time the faster XLSX writer (sheet
text built in one buffer, parts deflated in pieces on every core); their "before" is the last
measurement, on the date given.

| Case | 1 M rows (min–max) | before | 10 M rows (min–max) | before |
|---|---:|---:|---:|---:|
| `export.data.xlsx` | 0.89 s (0.74–0.91 s), 244 MB | 1.72 s (2026-12-03) | 2.04 s (1.94–2.13 s), 1.66 GB | 2.29 s (2026-12-03) |
| `export.data.measure_iterator_xlsx` | 1.31 s (1.16–1.34 s), 244 MB | 1.57 s (2026-12-07) | 3.06 s (2.98–3.12 s), 1.66 GB, another gate running | 2.70 s (2026-12-07) |
| `export.data.measure_time_crossed` (CSV) | 7.44 s (7.32–7.56 s), 230 MB | refused | 14.83 s (14.36–15.02 s), 1.66 GB | refused |
| `export.data.measure_time_sorted` (CSV) | 9.03 s (8.96–9.49 s), 1.91 GB | refused | stopped at 120 s with 5,067 rows (122.1 s), 2.70 GB | refused |

The files hold the first 30,000 (CSV) and 150,000 (XLSX) rows in the visual's order and say
`total_rows` null (rows left out); deflated in pieces, an XLSX file grows a little (150,000 rows
of 4 columns: 3.787 to 3.792 MB). Each
group of the two new cases is evaluated by the general evaluator; before the grouped distinct
values (a column's values in a group's context read from one scan grouped by the group's column),
the crossed case took 26.98 s at 1 M rows and 65.63 s at 10 M, and the sorted case 21.24 s at 1 M
and 4,695 rows in its 120 s at 10 M. The sorted case evaluates `TOTALYTD` per customer in the
order of the customers' totals, one cached scan per distinct year-to-date range: its peak is the
aggregation cache's 2 GB cap, and at 10 M rows the scans the cache cannot keep stop it at the
export's budget (G159).

### After G159 (2026-12-09)

Indicative only: 3 runs each on 2026-12-09 in the night, each case started on a quiet machine
(the bench's own check) with no other build or bench running; before and after measured in the
same session, the "before" with a build of `main` at `5f15eb84`. Both cases export a table
visual whose measure only the general evaluator computes, to CSV (G142):
`export.data.measure_time_sorted` is `Ventes[ClientKey]`, `[Total]` and `[Total YTD]` sorted by
`[Total]` descending, `export.data.measure_time_crossed` is `Ventes[Date]`, `Produit[Produit]`
and `[Total YTD]`.

| Case | 1 M rows (min–max) | before | 10 M rows (min–max) | before |
|---|---:|---:|---:|---:|
| `export.data.measure_time_sorted` | 5.07 s (4.91–5.13 s), 697 MB | 7.61 s, 1,933 MB | 10.28 s (10.13–10.32 s), 1,664 MB | stopped at 120 s with 5,279 rows (122.03 s), 2,696 MB |
| `export.data.measure_time_crossed` | 8.29 s (8.16–8.57 s), 244 MB | 8.08 s, 244 MB | 17.01 s (16.90–17.10 s), 1,664 MB | 16.36 s, 1,664 MB |

The sorted case now writes its 30,000 rows at 10 M rows (at 1 M rows both builds write the same
706,460 bytes). Its groups are known before they are evaluated, so the storage engine's grouped
scans by customer keep those 30,000 customers' groups instead of 1,000,000: each customer's dates
come from one grouped scan instead of a scan of the fact per customer (1,000,000 customers by
1,826 dates was past the 64 MB cap of that scan), and each year-to-date range's scan holds 30,000
groups and stays in the cache, where 1,000,000 groups emptied it every 85 ranges. The 10 M-row
peak is the model's columns. The crossed case's path did not change; its two builds are within
the spread of these runs (14.83 s at 10 M rows on 2026-12-08).

### After G139 (2026-12-07)

Indicative only: 3 runs each at 10 M rows, before and after the change in the same session,
another agent's tests running at the same time. PostgreSQL and MySQL decode each value from the message buffer into its column, the
columns reach the refresh packed, and each chunk is appended on a thread of its own while the
next one is read. The server sends the rows in about 5.5 s on its own (same machine, WSL2).

| Case | Before | After | Peak after | Load phase before → after |
|---|---:|---:|---:|---:|
| `refresh.pg` | 21.29 s (21.29–21.82 s) | 10.99 s (10.69–11.16 s) | 1.27 GB | 16.4 s → 6.05 s |
| `refresh.mysql` | 24.31 s (24.29–25.22 s) | 12.76 s (12.51–12.86 s) | 1.27 GB | 19.7 s → 7.95 s |
| `refresh.csv` (reference) | 8.92 s (one warm-up run) | 8.48 s (8.12–8.61 s), on 2026-12-08 | 1.28 GB | → 3.63 s |

The CSV case's timed runs took 0.05 s with both builds and reported no load or encoding phase,
so on 2026-12-07 one warm-up run of each build was given instead (8.92 s before, 8.59 s after).
The CSV figure after the change is now a median of 3 runs of the fixed bench (next paragraph), measured
again on 2026-12-08 on the same build, other agents' builds on the machine: load 3.63 s,
encoding 4.17 s. The build before the change carried a few profiling timers (its PostgreSQL
time matches the 21.25 s of 2026-12-03). The encoding (4.3–4.5 s) did not change.

**The file refreshes measured nothing from 2026-12-03 to 2026-12-08.** Since G126 (merged on
2026-12-03 at 09:19), `model.refresh` keeps a table whose query and local files did not change
since the session's last refresh. The bench's warm-up refreshed `Ventes`, so each timed run of
`refresh.csv`, `refresh.parquet`, `refresh.excel` and `refresh.json` reused its rows, wrote
nothing and took a few milliseconds. The database cases always ran: a query that reads a
connector is never reused. The only figures in this document taken with that bench are the CSV
row of this section, which used the warm-up for that reason. Every other file-refresh figure
above was measured before G126 was merged (the table of 2026-12-02 and the sections of
2026-12-03 down to *After G137 and G138: streams*), or with `bicraft-cli refresh` and the Parquet
load bench (G136), which this did not affect. The bench now refreshes with `full: true`. A
case fails when a timed run is more than ten times faster than a warm-up of at least 0.25 s,
or when a refresh loads no rows (`check_runs`, `refreshed_rows` in `xtask/src/bench.rs`).
`navigate.excel`, whose process keeps the sheet's used range (G138), now runs each time in a
process of its own, so its median is the Navigator's first look at the file, as its budget row
gives it.

### DirectQuery on a busy machine (2026-12-08)

A run of the bench on 2026-12-08 at 10 M rows (3 runs) gave `dq.pg.grouped` 20.2 s and
`dq.pg.sumx` 20.5 s, against 1.58 s for the grouped visual on 2026-12-02. The grouped statement
took 5.4–5.7 s on the server, and `dq.pg.rows` took 2.1 s to read the 1,000 rows of `Produit`.
Those runs shared the machine with other agents' builds and tests. They measured the machine,
not BIcraft, and no figure of this document comes from them.

- **Not a regression.** The same build on a quiet machine (no build, CPU under 15 %), one run:
  `dq.pg.grouped` 1.96 s, `dq.pg.sumx` 2.13 s, the `Produit` read of `dq.pg.rows` 63 ms. The grouped
  statement alone took 1.47–1.51 s in `psql` (1.84 s under `EXPLAIN ANALYZE`, a parallel plan
  with 2 workers). The code that sends a visual's statements (the query's columns, the
  dimension's key check, the folding check) predates 2026-12-02, so there was nothing to bisect.
- **A busy machine reproduced.** With 20 busy loops on the 20 threads, one run of
  `dq.pg.grouped` took 5.22 s and its statement 4.4 s on the server: the WSL server shares the
  CPU like any process, and its own time tripled, as on 2026-12-08. A CPU load alone did not
  reproduce the rest of the 20 s; the builds of that run also used memory and disk.
- **BIcraft's own share.** Each evaluation of a visual opened a connection of its own: about
  ten per refresh of the visual (TCP, TLS, SCRAM sign-in), about 55 ms each on the local server
  (a `psql` connection to it takes 44–49 ms), about 0.5 s of a refresh. The connectors of a
  session now share their idle connections
  ([data-sources.md](../formats/data-sources.md#postgresql), *Connections*): the whole
  `dq.pg.grouped` process (warm-up and 3 runs) opened 2 connections. Each reuse sends one empty
  query (about 0.01 ms on the server).
- **The bench.** It now waits for a quiet machine before each case and marks a case that ran
  beside a build `BUSY MACHINE` (method above).

Indicative: 3 runs each on a quiet machine (no build, CPU 11–14 % before each case), before and
after the change on the same day. The grouped statement's own time varies by a few tenths of
a second between runs, so part of each difference is the server's.

| Case | Before | After | Peak after |
|---|---:|---:|---:|
| `dq.pg.grouped` | 1.80 s (1.75–1.86 s) | 1.16 s (1.12–1.26 s) | 0.03 GB |
| `dq.pg.sumx` | 2.00 s (1.96–2.09 s) | 1.49 s (1.46–1.51 s) | 0.03 GB |
| `dq.pg.rows` | 6.12 s (6.06–6.21 s) | 6.13 s (6.11–6.28 s) | 0.86 GB |

`dq.pg.rows` did not move: its time is the 8.0 M fact rows it reads back (G141). Its 1,000-row
`Produit` read went from 131 ms to 8 ms.

### After G141, rows coded as they stream (2026-12-08)

`dq.pg.rows` reads 8.0 M rows of 3 columns back from PostgreSQL (its measure, a `SUMX` over an
`IF`, is not sent). Timers placed for the profile (removed since) split a run of 5.6–7.0 s
into about 3 s to read and decode the rows, 2–3 s to turn them into the table's columns (a
table of one value per row, converted, copied, then hashed row by row) and 0.5 s to evaluate
the visual. Each column is now coded as its rows stream, on the thread that decodes them
([model-objects.md](../formats/model-objects.md) "DirectQuery evaluation", *Rows read*): building
the columns went from 2–3 s to about 0.1 s, and the coding adds 0.5–1 s to the read. Coding on a
second thread was slower (4.6–5.1 s): on this processor, whose cores run at different speeds,
the decoding thread slowed down by about half while the other one was busy.

Indicative: 3 runs each, 10 M rows, a quiet machine (CPU 6–13 % before each case), before and
after the change on the same day; the build before carried the profile's timers, which only
print.

| Case | Before | After | Peak before | Peak after |
|---|---:|---:|---:|---:|
| `dq.pg.rows` | 5.59 s (5.42–6.05 s) | 4.17 s (3.25–4.79 s) | 0.87 GB | 0.24 GB |
| `dq.pg.grouped` | 1.23 s (1.15–1.25 s) | 1.16 s (1.13–1.20 s) | 0.03 GB | 0.03 GB |
| `dq.pg.sumx` | 1.47 s (1.44–1.52 s) | 1.46 s (1.45–1.49 s) | 0.03 GB | 0.03 GB |

The fact's read itself, as the visual's note gives it, went from 5.01 s to 2.77 s. What is left
of `dq.pg.rows` is mostly decoding the rows the server sends (about 2.5–2.9 s); its runs vary by
about 1.5 s.

### After G212, a continuous axis reduced from its codes (2026-12-21)

A line over a continuous axis of 1,000,000 categories draws its whole range reduced to at most
3,500 points ([render.md](render.md#continuous-axes-past-their-points-2026-12-20-35)). The
second step of G212 takes those points straight from the column store's codes, without a group,
a row or a JSON value per category. Case: a PBIX of one 1,000,000-row table built by BIcraft
(`X` whole numbers 0–999,999, `D` the dates from 1900-01-01, `Y` a sum with a spike), saved and
reopened by `bicraft-cli run`, a line of Sum(Y) by X and one by D. Release builds of this
branch and of the first step (commit 7cb632f5), run in turn on one Windows laptop at 24–46 % CPU
load from other sessions (indicative).

| Case | First step | Codes |
|---|---:|---:|
| `visual.rows`, number axis (wall time less the open, median of 9; range) | 538 ms (480–562 ms) | 203–221 ms (187–251 ms) |
| `visual.rows`, date axis (same) | 911 ms (878–953 ms) | 207–214 ms (200–245 ms) |
| Evaluation of the whole range (`evaluation_ms`, 12 runs), number axis | — | 125–152 ms |
| Same, date axis | — | 121–162 ms |
| Same pinned to one core (5 runs each), number / date | — | 115–120 ms / 119–139 ms |

The two "Codes" medians are two series of 9 runs. The rest of `visual.rows` beyond the
evaluation is writing the 3,499 rows kept as JSON. Before G212 the same range took 3.6–5.3 s.

### After G233, rows sorted by keys made once (2026-12-22)

Sorting many rows by text built both texts' collation keys at every comparison, on one thread.
Each row's keys are now made at most twice and the rows sorted by blocks on the scan pool
([storage-engine.md](storage-engine.md), "Sorting many rows"). Case: a PBIX built by BIcraft of
10 M sales and 2,000,000 customers, whose names are stored in order ("in order"), and the same
customers under shuffled, accented names ("shuffled"). One release build with the change switched
off and on, run in turn, a new process and an emptied cache each time, aggregations off, on one
Windows laptop at 48–100 % CPU load from other sessions (indicative). Ranges of 3 runs; every
answer is the same off and on.

| Case | Before | After |
|---|---:|---:|
| Slicer of 2,000,000 customers, shuffled | 166–182 s | 5.5–5.7 s |
| Same, in order | 6.6–7.7 s | 3.4–3.5 s |
| Table of 2,000,000 customers and their sales, in order | 93–122 s | 10.9–13.8 s |
| Table of 200,000 rows, store × product | 10.0–12.3 s | 1.7–2.1 s |
| Table of 60,000 rows, product × month | 3.2–3.7 s | 1.4–1.7 s |
| `ORDER BY` a stored text of 2,000,000 values, shuffled | 85–94 s | 5.2–5.4 s |
| Same, in order | 3.2–3.5 s | 3.3–3.9 s |
| `ORDER BY` a computed text, shuffled | 97–107 s | 11.5–12.1 s |
| `TOPNSKIP` over 2,000,000 customers, shuffled | 93–96 s | 10.3–11.2 s |
| Data view sorted by name, shuffled | 13.6–15.5 s | 2.9–3.4 s |
| A filter's value list (`column.values`), shuffled | 13.5–14.1 s | 2.5–2.7 s |

An `ORDER BY` whose rows already come in order gains nothing: the old sort compared each row once.
Peak memory is the same within 2 % but for `ORDER BY` and `TOPNSKIP`, 3 to 6 % more (1,487 →
1,571 MiB at most for the shuffled `ORDER BY`).

A `SUMMARIZE` of the 10 M sales by customer and year makes more than the 2,000,000 rows a table
may hold. Its groups are now counted from the columns' codes before a row is read as values, same
machine and method, 3 runs: refused in 3.6–4.2 s instead of 46–50 s, 825 MiB at the peak instead of
4,427. A grouping counted this way and then kept (60,000 groups of the same sales, 2 runs) shows
no cost above the noise: 62–64 s before, 62–74 s after.

The same day, the ends of a text column stopped ranking all of it
([storage-engine.md](storage-engine.md), "Ranks and ends of a large column"). Same model, shuffled
names, two release builds run in turn on the same laptop shared with other sessions, a new process
and an emptied cache for each case but the two `TOPN`, which share one (indicative). Ranges of 3 runs, 5 for
`FIRSTNONBLANK` before, run apart from the 3 after; every answer is the same.

| Query over 2,000,000 names | Before | After | Peak before | Peak after |
|---|---:|---:|---:|---:|
| `MIN` | 13.3–17.7 s | 0.5–0.6 s | 2,538 MiB | 951 MiB |
| `MAX` | 13.9–15.6 s | 0.5–0.8 s | 2,537 MiB | 936 MiB |
| `FIRSTNONBLANK(…, 1)` | 171–505 s | 1.1–2.3 s | 1,005 MiB | 936 MiB |
| `TOPN` of 10 names, first | 30.3–41.4 s | 4.3–10.3 s | 1,677 MiB | 1,663 MiB |
| `TOPN` of 10 names, last | 28.1–51.1 s | 1.6–3.0 s | 1,677 MiB | 1,663 MiB |

Before and after alike, the next `MIN` or `MAX` of the column is immediate.

### One order of texts, G253 and G233 (2026-12-23)

`cargo run -p bicraft-engine --example text_order_bench`: a CSV of 1,000,000 rows, one distinct text each (a
first name, three in eight with an accent, a hexadecimal number and the row's), before and after, each run a new
process, the two in turn. Test-profile builds (opt-level 1) on a cloud machine of 4 cores with nothing else
running. Medians of 5 runs, ranges in brackets, in ms.

| Case | en-US before | en-US after | fr-FR before | fr-FR after |
|---|---:|---:|---:|---:|
| Data view sorted by the text | 1,122 (1,077–1,592) | 806 (774–840) | 8,068 (6,999–8,526) | 945 (891–1,168) |
| The column's list of values | 1,104 (898–1,151) | 1,045 (1,009–1,157) | 2,298 (2,273–2,693) | 1,202 (1,186–1,397) |
| `MIN` over a tenth of the rows | 2,474 (2,130–2,964) | 17 (17–19) | 2,472 (2,344–2,600) | 59 (55–68) |
| `ORDER BY` a computed text | 3,254 (3,043–3,655) | 1,988 (1,942–2,007) | 3,041 (2,904–3,315) | 2,367 (2,216–2,497) |
| `COUNTROWS` of a `SUMMARIZE` of 60,000 groups | 2,577 (2,499–3,197) | 191 (186–199) | 3,965 (3,765–4,151) | 270 (249–276) |

The en-US lists went by lower case before, a cheaper order than the language's. `MIN` before made the
column's ranks, which the next query then found: `MIN` by group took 2 ms after it, and takes 706–786 ms now that
it makes them itself.

### After G240, sets of customers kept as codes (2026-12-22)

New, returning and best customers were sets of values: each customer was looked up by key, and its
first purchase date or its rank evaluated on its own. The sets now stay codes of the column, and one
value per customer is one grouped scan ([storage-engine.md](storage-engine.md), "Sets of
customers", "One value per customer"). Same model of 10 M sales and 2,000,000 customers, five years
of dates, a release build without G233's ranks and G240 and one with both, run in turn on the same
laptop shared with other sessions, an emptied cache for each query (indicative). Ranges of 4 runs; every
answer is the same, and three of the 60 months, asked one by one, agree where the old build gives no answer
for all.

| Measure | Before | After |
|---|---:|---:|
| New customers by year, `EXCEPT` with the earlier buyers | 9.2–47.1 s | 1.0–5.8 s |
| Same by month (60 months) | no answer in 600 s (1 run) | 3.9–10.9 s |
| New customers by year, `FILTER` on the first purchase date | 32.3–118.9 s | 0.8–3.5 s |
| Customers whose first purchase is after a date, `ADDCOLUMNS` then `FILTER` | 11.6–36.2 s | 1.8–5.3 s |
| Returning customers by year, `INTERSECT` | 9.4–28.9 s | 0.6–1.4 s |
| Customers over an amount, `ADDCOLUMNS` then `FILTER` | 2.7–19.9 s | 0.5–1.6 s |
| Sales of those customers, by segment | 5.5–16.3 s | 1.6–3.8 s |
| Customers over an amount, `FILTER` alone | 0.7–2.3 s | 0.5–1.2 s |
| `RANKX(ALL(customers), …)` for every customer, `SUMMARIZECOLUMNS` | 11.7–33.5 s | 1.5–5.6 s |
| Same, `ADDCOLUMNS` | no answer in 600 s (1 run) | 1.7–4.3 s |

`FILTER` alone was already one grouped scan: its two ranges overlap, no gain is claimed. Peak memory
over the whole series, the two queries without an answer left out: 3,578 MiB before, 2,190 MiB after.

## Power Query steps by blocks (2026-12-22)

G248: the M evaluator's steps on columns, over blocks, instead of row by row
([formats/data-sources.md](../formats/data-sources.md), *Steps by blocks*). The same release build
(without LTO) evaluates each query row by row (`SourceOptions::by_rows`), then on columns. Ranges
of 3 runs on one Windows laptop (the one of [Machine](#machine), 20 threads) while other sessions
compiled (10 to 14 compiler processes), so indicative; the load is the processor's when the runs
start. The first bench checks that both ways give the same table.

The queries of `crates/data/examples/m_steps_bench.rs` over generated CSV files of 1,000,000 rows
(`wide`: 250,000 rows of 24 columns): `steps`, the 30 applied steps of the editor's speed test, a
merge with a small table and a group by included; `wide`, a type change on every column, a filter
and a computed column; `merge`, 1,000,000 orders joined to 200,000 clients, two columns expanded, a
group by of 40,000 names. *Preview* reads the first 200 rows of the last step, *whole* all of them.

| Query | Row by row | By blocks |
|---|---:|---:|
| `steps`, preview | 43.0–45.8 s | 0.74–0.81 s |
| `steps`, whole | 42.5–46.4 s | 0.79–1.03 s |
| `wide`, preview | 0.43–0.46 s | 0.22–0.25 s |
| `wide`, whole | 9.0–10.2 s | 0.47–0.53 s |
| `merge`, preview | 14.1–16.4 s | 0.89–1.00 s |
| `merge`, whole | 16.0–18.7 s | 0.89–0.91 s |

Load at the start of each query: 93 to 96 %.

The editor and a refresh, through the engine's commands (the editor's speed test of
`crates/ui/src/tests/pq_speed_tests.rs`; `model.refresh` of a PBIX holding the one table, every
query run again):

| Action | Row by row | By blocks | Load |
|---|---:|---:|---|
| Open the editor on `steps`, last step shown (window) | 29.9–42.5 s | 0.63–0.88 s | 66–100 % |
| Click five steps in a row (two previews read) | 1.2–1.5 s | 0.42–0.58 s | same |
| Refresh `steps` (24 rows stored) | 30.8–39.1 s | 0.80–0.91 s | 77–100 % |
| Refresh the first 19 steps, before the group by (884,444 rows, 11 columns stored) | 33.6–40.2 s | 3.8–4.0 s | same |
| Refresh `wide` (249,973 rows, 23 columns stored) | 12.1–14.6 s | 1.9–2.1 s | same |
| Refresh `merge` (40,000 rows stored) | 19.7–23.9 s | 2.9–3.7 s | same |

What a refresh does after M, encoding the rows and writing the file, did not change, so it is now
a large part of it (from the command's `phases_ms`, medians of the 3 runs):

| Refresh | M, row by row | M, by blocks | Encoding (by blocks) | Encoding's share, before → after |
|---|---:|---:|---:|---:|
| `steps` | 34.0 s | 0.80 s | 0.04 s | under 1 % → 5 % |
| Its first 19 steps | 38.0 s | 1.96 s | 1.85 s | 3 % → 46 % |
| `wide` | 11.1 s | 0.77 s | 1.12 s | 10 % → 56 % |
| `merge` | 17.8 s | 1.06 s | 2.53 s | 13 % → 70 % |

### From the columns to the file (2026-12-22)

G248, second lot: a refresh codes M's columns without a value per cell, encodes a table's columns
several at once and sorts texts on keys made once ([formats/data-sources.md](../formats/data-sources.md),
*From the columns to the file*). The same release build (without LTO), the change off then on, 3 runs
each, same laptop beside other sessions' builds; `crates/engine/examples/refresh_bench.rs`, CSV
files of 1,000,000 rows (`wide`: 250,000). `names` stores 1,000,000 distinct texts. *M* includes
making the coded columns.

| Refresh | M, off | M, on | Encoding, off | Encoding, on | Total, off | Total, on | Load, off / on |
|---|---:|---:|---:|---:|---:|---:|---:|
| `steps` (24 rows) | 0.51–0.62 s | 0.52–0.55 s | 0.03 s | 0.03 s | 0.58–0.68 s | 0.57–0.61 s | 99 / 100 % |
| Its first 19 steps (884,444 rows, 11 columns) | 0.99–1.13 s | 0.57–0.59 s | 0.90–0.99 s | 0.64–0.68 s | 1.98–2.22 s | 1.30–1.36 s | 71 / 32 % |
| `wide` (249,973 rows, 23 columns) | 0.53–0.60 s | 0.28–0.31 s | 0.74–0.89 s | 0.27–0.32 s | 1.39–1.51 s | 0.62–0.72 s | 34 / 38 % |
| `merge` (40,000 rows) | 0.63–0.74 s | 0.61–0.65 s | 1.66–1.79 s | 0.12–0.16 s | 2.44–2.55 s | 0.79–0.81 s | 39 / 42 % |
| `names` (1,000,000 rows) | 2.1–2.3 s | 2.0–2.1 s | 11.9–57.1 s | 4.0–4.2 s | 14.2–59.5 s | 6.3–6.4 s | 13 / 54 % |

One run of `names` without the change took 59.5 s, the two others 14.2 and 16.7 s; the machine was
shared and the cause was not looked for. The table files written with the change off and on are the
same byte for byte (`rows`, `wide`, `merge` and `names`, 272 files).

### Aggregations and row functions (2026-12-22)

G248, third lot: the usual aggregations of `Table.Group`, and row functions with `let`, `try`, `is`,
`List.Contains` and an optional field, run by blocks. The query `group` of `m_steps_bench`: over
1,000,000 orders of 200,000 clients, two added columns and a filter made of these, then a group by
client with eight aggregations. Same release build (without LTO), the change off then on, 3 runs each,
same laptop beside other sessions' builds; M alone, no file written.

| Query | Row by row | By blocks, change off | By blocks, change on | Load, off / on |
|---|---:|---:|---:|---:|
| `group`, preview | 13.0–15.6 s | 7.4–7.6 s | 0.31–0.33 s | 29 / 12 % |
| `group`, whole | 13.6–15.9 s | 7.0–7.6 s | 0.35–0.42 s | same |
| `merge`, preview | 10.3–11.0 s | 0.53–0.57 s | 0.39–0.59 s | 15 / 25 % |

### Steps that reshape tables (2026-12-22)

G248, fourth lot: `Table.Combine`, unpivot, pivot, split and combined columns, records expanded and
every kind of join on columns. The query `shape` of `m_steps_bench`: 1,000,000 orders combined with
100,000 of them, one column split in two then put together, a full join with 200,000 clients, four
columns unpivoted, then pivoted back. Same release build (without LTO), the change off then on, 3 runs
each, same laptop beside other sessions' builds; M alone, no file written.

| Query | Row by row | Change off | Change on | Load, off / on |
|---|---:|---:|---:|---:|
| `shape`, preview | 20.0–22.4 s | 15.9–16.5 s | 1.69–1.73 s | 23 / 18 % |
| `shape`, whole | 21.6–28.6 s | 19.6–20.9 s | 2.1–2.4 s | same |

### The remaining steps (2026-12-23)

G248, fifth lot. One kind of step at a time (`ONE_STEP` of `m_steps_bench`) over 200,000 typed orders
of 40,000 clients, the whole table, the time of reading and typing the CSV file (about 0.08 s)
included. Same release build settings (without LTO), before then after, 3 runs each, a shared cloud
machine of 4 threads (Linux); M alone, no file written. A function without a compiled form is run by
the workers' own evaluators, so its gain follows the number of threads; the first four rows are
compiled.

| Step | Row by row | Before | After |
|---|---:|---:|---:|
| `catch`: `try … catch (e) => -1` | 0.76–0.87 s | 0.23–0.25 s | 0.10 s |
| `tried`: `let t = try … in if t[HasError] …` | — | 0.35–0.51 s | 0.09 s |
| `calls`: a function of the query | 0.76–1.01 s | 0.25–0.26 s | 0.09–0.11 s |
| `lists`: `List.Max({…})`, then `Text.Combine({…}, "-")` | 1.35–1.89 s | 0.80–1.54 s | 0.22–0.26 s |
| `parts`: `Text.Split(…){0}` | 1.03–1.18 s | 0.52–0.54 s | 0.18–0.29 s |
| `ratio`: a group's `List.Sum(…) / List.Sum(…)` and `Max − Min` | 0.92–0.94 s | 0.28–0.29 s | 0.13–0.14 s |
| `inner`: `List.Sum(List.Transform(…))` | 0.69–0.79 s | 0.20–0.28 s | 0.10–0.11 s |
| `texts`: `Text.Combine([Order], ", ")` | 0.78–1.51 s | 0.18–0.26 s | 0.11–0.14 s |
| `picked`: `List.Sum(Table.SelectRows(_, …)[Value])` | 0.72–0.94 s | 0.21–0.22 s | 0.15–0.20 s |
| `nocase`: a group by, texts whatever their case | 0.95–0.99 s | 0.37–0.43 s | 0.12–0.15 s |
| `alike`: `Table.Distinct`, texts whatever their case | 0.87–0.98 s | 0.26–0.34 s | 0.12–0.14 s |
| `lengths`: split by positions and by lengths | 1.20–1.46 s | 0.23–0.26 s | 0.23–0.24 s |
| `ends`: split from the end, by repeated lengths | 1.21–2.38 s | 1.15–1.35 s | 0.22–0.23 s |
| `merged`: `Table.CombineColumns` by a function | 0.85–0.90 s | 0.49–0.55 s | 0.16–0.17 s |
| `local`: a local group by of 40,000 runs | 0.74–0.77 s | 0.22–0.34 s | 0.05–0.06 s |
| `records`: a record a row, then expanded | 0.97–1.03 s | 0.38–0.40 s | 0.28–0.41 s |

Splitting by positions and lengths from the start of the text ran by blocks already. A record a row
gains nothing measurable: making the records takes the time. `group`, compiled before, takes about as
long (3 % more instructions under callgrind on 40,000 rows, one worker).

A Parquet file and a connector's rows give columns to a query with more steps than the fast paths
take (a filter, an added column, a group by). 300,000 rows of six columns, 3 runs each in turn, same
machine:

| Source | Before | After | Peak memory |
|---|---:|---:|---:|
| Parquet | 0.37–0.38 s | 0.22–0.24 s | 141 → 99 MB |
| Connector handing rows of values | 0.42–0.44 s | 0.25–0.26 s | 105 → 43 MB |
| Workbook (tried, not kept) | 0.66–0.82 s | 0.51–0.64 s | 190 → 141 MB |

Refresh of `names`, 1,000,000 distinct texts, 3 runs each in turn, same machine; the column files are
the same byte for byte:

| Phase | Before | After |
|---|---:|---:|
| M, its codes and the canonical form of its texts | 2.92–3.82 s | 1.19–1.48 s |
| Encoding | 2.37–2.88 s | 2.59–2.93 s |
| Total | 6.17–7.30 s | 4.12–4.71 s |

### Every step of the menus on large tables (2026-12-24)

G248, sixth lot. The steps the editor's menus write, each on the tables it suits (192 queries of
`crates/data/examples/m_menu_bench.rs`), one at a time, over three unlike Parquet files of synthetic rows: **texts**, 5,000,000 rows of 12 columns, 11 of them texts,
one with nulls; **numbers**, 10,000,000 rows of 10 columns (whole numbers, decimals, dates, times, a logical, nulls);
**wide**, 2,000,000 rows of 150 columns. The whole step, its source read before; before then after, a shared cloud
machine of 4 threads (Linux), a release build without LTO. Two or three runs after; before, two runs, or one where the time
is given alone. M alone, no file written.

| Step | Table | Before | After |
|---|---|---:|---:|
| Replace errors | texts | 11.6 s | 0.06–0.08 s |
| Use headers as first row (`Table.DemoteHeaders`) | texts | 11.8 s | 0.32–0.38 s |
| Remove blank rows | texts | 7.5–9.2 s | 0.33–0.35 s |
| Group, all rows, then expand | texts | 28.6 s | 0.39–0.45 s |
| Split a column into rows | texts | 19.3 s | 0.60–0.66 s |
| Merge queries, then aggregate | texts | over 30 s, stopped | 0.87–0.92 s |
| Sort by a text | texts | 7.0–7.1 s | 0.72–0.74 s |
| Sort by two texts | texts | 8.2 s | 0.78 s |
| Filter between two dates | numbers | 4.3–4.5 s | 0.44–0.45 s |
| Sort by a number | numbers | 4.4–4.9 s | 0.95–1.01 s |
| Sort by a date, then a number | numbers | 6.7 s | 1.60–1.65 s |
| Round to two decimals | numbers | 3.9–4.2 s | 1.71–2.02 s |
| Decimals to whole numbers | numbers | 2.9 s | 0.70–0.76 s |
| Decimals to text | numbers | 3.0–3.2 s | 0.76–0.79 s |
| Count distinct rows by group | numbers | 7.9–8.2 s | 1.92–1.99 s |
| Pivot 19 columns | numbers | 6.8–7.5 s | 2.69–2.83 s |

The steps that ran by blocks already take about as long as before; the slowest left is
Parse JSON, 3.9 s for 10,000,000 texts. The source of `wide` was refused before (more than
100,000,000 cells); now a sort or a filter of it takes 0.3 to 0.4 s, and holds a row number for each row kept
instead of the 150 columns again.

Ten steps one after the other: `texts` 6.3 → 3.6–3.9 s and 953 → 520 MB more than the source; `numbers`, with a
merge, a sort, a group and an expand, 24.9 → 5.7 s and 6.4 → 1.1 GB; `wide` 1.2–1.3 s and 230 MB. Over 20,000,000
rows of `numbers` the steps tried take about twice as long as over 10,000,000, the chain 13.3 s.

A preview of the first 1,000 rows, nothing read before, over `texts`:

| Preview after | Before | After | Peak memory |
|---|---:|---:|---:|
| Split into columns, remove duplicates, unpivot, merge or append queries | 8.7–9.4 s | 0.10–0.18 s | 3.3–4.1 GB → under 0.1 GB |
| A filter that keeps one row in 500 | 8.6–8.7 s | 0.64–0.76 s | 4.0 → 0.4 GB |
| A step that needs every row (a sort, a group, a count) | 8.1–8.8 s | 2.3–2.8 s | 3.3–3.9 → 1.7–2.0 GB |

### Row functions, lookups and records (2026-12-28)

G1044 and G1045. Custom columns people write and the steps the editor's windows write, fifty-three wordings
(`crates/data/examples/m_rows_bench.rs`), over synthetic CSV files read before: 1,000,000 and 5,000,000 rows of nine columns, a table of 200 rows, one of 10,000, and
eight files that hold the same number of rows in all. The whole step, in a process of its own; the memory is the peak beside what the sources hold. The tree before
and after in turn on one shared cloud machine of 4 cores (Linux, a release build): medians of three turns at 1 M rows, middle of two at 5 M. Stopped: not finished after 20 seconds.

```text
cargo run --release -p bicraft-data --example m_rows_bench -- DIR ROWS [SECONDS] [rows] [NAME…]
```

| Step | 1 M before | 1 M after | 5 M before | 5 M after |
|---|---:|---:|---:|---:|
| Rows of a table of 200 by a code: `Table.SelectRows(Rates, each [Code] = r[Code]){0}[Rate]` | stopped | 0.64 s, 10 MB | stopped | 3.72 s, 40 MB |
| The same, and a date: `… and [From] <= r[Day]`, added up | stopped | 0.98 s, 13 MB | stopped | 6.52 s, 40 MB |
| Rows of a table of 10,000 by a code | stopped | 0.78 s, 39 MB | stopped | 6.00 s, 144 MB |
| `Rates{[Code = [Code]]}[Rate]` | 2.28 s, 8 MB | 0.46 s, 13 MB | 11.7 s, 38 MB | 1.98 s, 38 MB |
| `List.Contains(Rates[Code], [Code])`, a filter | stopped | 0.03 s, 13 MB | stopped | 0.15 s, 58 MB |
| `Values{List.PositionOf(Codes, [Code])}` | 2.08 s, 11 MB | 0.03 s, 11 MB | 13.3 s, 45 MB | 0.18 s, 40 MB |
| A running total by `List.Generate` | stopped | 1.54 s, 152 MB | stopped | 7.93 s, 746 MB |
| The row before: `Buffered{[I] - 1}[Amount]` | 1.16 s, 18 MB | 0.37 s, 21 MB | 5.93 s, 76 MB | 1.85 s, 77 MB |
| The value before, in a list | 0.58 s, 39 MB | 0.09 s, 72 MB | 3.04 s, 193 MB | 0.52 s, 306 MB |
| After a merge, `Table.RowCount([C])` | 1.02 s, 13 MB | 0.22 s, 15 MB | 5.21 s, 51 MB | 1.49 s, 54 MB |
| After a merge, `[C]{0}?[Name]?` | 1.23 s, 31 MB | 0.28 s, 41 MB | 6.31 s, 112 MB | 1.84 s, 166 MB |
| After a merge, `List.Sum([C][Limit])` | 1.20 s, 13 MB | 0.27 s, 15 MB | 6.34 s, 51 MB | 2.05 s, 58 MB |
| Group by, two sums under a condition | 0.66 s, 20 MB | 0.11 s, 20 MB | 4.82 s, 61 MB | 0.51 s, 61 MB |
| Combine files: eight files, a function for each, then types | 1.27 s, 855 MB | 0.29 s, 247 MB | 6.54 s, 4.3 GB | 1.49 s, 1.3 GB |
| Replace values by functions of the row | 1.90 s, 640 MB | 0.10 s, 47 MB | 10.00 s, 3.2 GB | 0.73 s, 218 MB |
| Replace nulls by another column | 1.41 s, 640 MB | 0.07 s, 32 MB | 7.57 s, 3.2 GB | 0.38 s, 118 MB |
| Split column by a function | 2.04 s, 830 MB | 0.15 s, 40 MB | 10.4 s, 4.1 GB | 1.15 s, 179 MB |
| Split column, the rest in a list | 1.97 s, 929 MB | 0.10 s, 110 MB | 9.79 s, 4.6 GB | 0.57 s, 474 MB |
| A column from examples | 0.92 s, 29 MB | 0.51 s, 27 MB | 7.69 s, 110 MB | 2.72 s, 105 MB |
| Each word of a text in proper case | 0.58 s, 37 MB | 0.47 s, 34 MB | 3.42 s, 128 MB | 2.99 s, 132 MB |
| The digits of a text | 0.60 s, 27 MB | 0.25 s, 26 MB | 2.80 s, 97 MB | 1.65 s, 99 MB |
| A text after the first dash | 0.35 s, 14 MB | 0.20 s, 14 MB | 2.16 s, 43 MB | 0.94 s, 51 MB |
| A date as text by a record of options | 0.49 s, 39 MB | 0.26 s, 39 MB | 3.54 s, 144 MB | 1.44 s, 140 MB |
| The first day of the month by `#date` | 0.33 s, 12 MB | 0.09 s, 13 MB | 2.16 s, 43 MB | 0.56 s, 41 MB |
| A record of three fields a row, then expanded | 1.30 s, 602 MB | 0.11 s, 68 MB | 6.01 s, 3.0 GB | 0.52 s, 335 MB |
| A list of two a row, then expanded into rows | 0.60 s, 451 MB | 0.09 s, 118 MB | 3.23 s, 2.2 GB | 0.57 s, 499 MB |
| `try`, a quarter of the rows failing, then expanded | 1.26 s, 642 MB | 0.73 s, 272 MB | 5.19 s, 3.1 GB | 3.67 s, 1.4 GB |
| `Table.FromRecords(Table.TransformRows(…))` | 2.70 s, 771 MB | 0.60 s, 302 MB | 13.6 s, 3.8 GB | 3.17 s, 1.5 GB |
| The same by `Record.TransformFields` | 2.85 s, 1.0 GB | 2.08 s, 838 MB | 14.9 s, 5.2 GB | 11.3 s, 4.2 GB |
| The first word of a list the text holds | 0.91 s, 19 MB | 0.95 s, 20 MB | 7.30 s, 75 MB | 5.36 s, 79 MB |
| Several replacements by `List.Accumulate` | 0.60 s, 37 MB | 0.54 s, 36 MB | 3.43 s, 138 MB | 3.24 s, 138 MB |
| Group by, the row of the largest | 0.35 s, 19 MB | 0.41 s, 19 MB | 2.43 s, 60 MB | 2.30 s, 65 MB |
| `try` failing on every row, then expanded | 1.93 s, 1.1 GB | 1.90 s, 1.1 GB | — | — |

The machine's speed changes by up to 1.6 times from one minute to the next, as the steps nothing was changed in show (a condition with `if`, 0.04–0.07 s): a difference under a third says nothing. The twenty other wordings
(split by a delimiter, merge and expand, group by, fill, replace a text, a list of literals…) already ran by blocks and take as long as before.

A lookup in a table of 10,000 rows costs a little more than in one of 200, not fifty times more. A running total by `List.Generate` took four times longer for twice the rows (1.9 s for 50,000, 10.9 for 100,000);
it follows the rows now. What still costs about as much for each row, and why, is in [G1044](../gaps-open.md#g1044-row-functions-what-is-still-computed-a-row-at-a-time-2026-12-28).

### Queries of large files, a piece at a time (2026-12-29)

G1074 ([formats/data-sources.md](../formats/data-sources.md#tables-read-in-pieces)). Synthetic files of nine columns: 100 CSV files of a folder, one CSV file and one Parquet file of as many rows each, a table of 100,000 rows, one of a quarter of the
rows and one of 1,000. Each query from its files, as a refresh takes it (each chunk dropped, no file written) or as the editor shows its first 1,000 rows; a process a query, the tree before and after in turn, on one shared cloud machine of 4 cores and
16 GB (Linux, a release build). Medians of 5 to 15 runs at 1 M rows and of 3 to 7 at 5 M; one run at 20 M, three for the lines measured again. Memory is the peak over what the process held.

```text
cargo run --release -p bicraft-data --example m_stream_bench -- DIR ROWS [RUNS] [rows|sum] [NAME…]
```

| Query | 1 M rows | 5 M rows | 20 M rows |
|---|---:|---:|---:|
| The files of a folder (100), put together and typed | 0.49 → 0.30 s, 356 MB → 88 MB | 2.33 → 1.50 s, 1.6 GB → 196 MB | 8.95 → 5.61 s, 4.9 GB → 490 MB |
| The same, a column computed | 0.55 → 0.32 s, 378 MB → 90 MB | 2.82 → 1.55 s, 1.7 GB → 206 MB | 11.1 → 6.05 s, 6.6 GB → 516 MB |
| The same, a group by of 100,000 groups | 0.47 → 0.18 s, 358 MB → 110 MB | 2.16 → 0.80 s, 1.7 GB → 164 MB | 8.80 → 2.76 s, 6.6 GB → 510 MB |
| A filtered CSV file and a Parquet file whose columns differ, put together | 0.48 → 0.49 s, 391 MB → 436 MB | 3.40 → 2.69 s, 1.9 GB → 926 MB | 11.1 → 10.7 s, 7.2 GB → 2.8 GB |
| One CSV file, a column by a condition | 0.34 → 0.33 s, 334 MB → 205 MB | 1.70 → 1.51 s, 1.3 GB → 227 MB | 7.27 → 6.11 s, 5.2 GB → 259 MB |
| One CSV file, a group by: sum, average, count, greatest | 0.26 → 0.16 s, 246 MB → 153 MB | 1.33 → 0.65 s, 1.2 GB → 157 MB | 6.10 → 2.79 s, 3.7 GB → 163 MB |
| A Parquet file, as many groups as rows | 0.18 → 0.12 s, 212 MB → 159 MB | 1.05 → 0.86 s, 950 MB → 858 MB | 4.27 → 3.98 s, 3.5 GB → 2.9 GB |
| A Parquet file, a sum and a distinct count for 420 groups | 0.13 → 0.10 s, 204 MB → 163 MB | 0.78 → 0.60 s, 796 MB → 269 MB | 3.54 → 2.24 s, 3.0 GB → 285 MB |
| A Parquet file, a median for 100,000 groups | 0.19 → 0.11 s, 210 MB → 86 MB | 0.84 → 0.53 s, 850 MB → 293 MB | 3.45 → 2.34 s, 3.0 GB → 869 MB |
| Distinct rows of two columns | 0.26 → 0.22 s, 237 MB → 159 MB | 1.47 → 1.10 s, 1.2 GB → 163 MB | 5.30 → 4.30 s, 3.6 GB → 163 MB |
| Merge with a table of 100,000 rows, two columns expanded | 0.46 → 0.39 s, 362 MB → 227 MB | 2.17 → 1.90 s, 1.5 GB → 259 MB | 8.66 → 7.01 s, 5.7 GB → 259 MB |
| Merge with a table of a quarter of the rows, inner | 0.14 → 0.14 s, 217 MB → 222 MB | 0.75 → 0.75 s, 911 MB → 364 MB | 3.19 → 3.17 s, 3.1 GB → 644 MB |
| A table of 1,000 rows merged with the large one | 0.20 → 0.14 s, 248 MB → 133 MB | 1.27 → 0.67 s, 1.2 GB → 139 MB | 4.66 → 2.02 s, 3.6 GB → 145 MB |
| Merge, full outer | 0.30 → 0.29 s, 415 MB → 358 MB | 1.47 → 1.52 s, 1.7 GB → 524 MB | 5.86 → 5.81 s, 6.3 GB → 725 MB |
| Merge, the rows without a match | 0.26 → 0.26 s, 289 MB → 356 MB | 1.25 → 1.27 s, 1.1 GB → 434 MB | 5.64 → 5.51 s, 4.7 GB → 645 MB |
| Merge, then a group by | 0.39 → 0.24 s, 248 MB → 129 MB | 1.83 → 1.07 s, 1.2 GB → 163 MB | 6.96 → 3.83 s, 3.6 GB → 151 MB |
| First rows after a sort, Parquet | 0.10 → 0.09 s, 206 MB → 197 MB | 0.54 → 0.46 s, 796 MB → 277 MB | 2.16 → 1.90 s, 2.9 GB → 279 MB |
| First rows after a sort, CSV | 0.33 → 0.14 s, 92 MB → 137 MB | 1.87 → 0.75 s, 92 MB → 163 MB | 6.39 → 2.40 s, 110 MB → 131 MB |
| First rows after a sort, a folder | 0.33 → 0.15 s, 344 MB → 68 MB | 1.79 → 0.74 s, 1.6 GB → 162 MB | 5.98 → 2.31 s, 6.3 GB → 516 MB |
| First rows after a group by, Parquet | 0.14 → 0.05 s, 202 MB → 76 MB | 0.89 → 0.23 s, 838 MB → 99 MB | 3.27 → 0.90 s, 3.0 GB → 99 MB |
| First rows after a group by, CSV | 0.23 → 0.17 s, 235 MB → 151 MB | 1.33 → 0.78 s, 1.2 GB → 131 MB | 5.43 → 2.88 s, 3.6 GB → 163 MB |
| First rows without duplicates | 0.23 → 0.20 s, 228 MB → 229 MB | 0.80 → 0.65 s, 836 MB → 267 MB | 2.83 → 2.22 s, 3.0 GB → 327 MB |
| First rows after a merge | 0.04 → 0.04 s, 40 MB → 41 MB | 0.13 → 0.13 s, 138 MB → 149 MB | 0.58 → 0.53 s, 460 MB → 445 MB |

| Query, one thread | 1 M rows | 5 M rows | 20 M rows |
|---|---:|---:|---:|
| The files of a folder (100), put together and typed | 0.87 → 0.69 s, 354 MB → 19 MB | 3.88 → 2.92 s, 1.6 GB → 55 MB | 16.2 → 13.1 s, 6.2 GB → 131 MB |
| The same, a column computed | 0.99 → 0.86 s, 364 MB → 69 MB | 4.56 → 3.67 s, 1.7 GB → 55 MB | 18.8 → 15.1 s, 6.5 GB → 155 MB |
| The same, a group by of 100,000 groups | 0.62 → 0.55 s, 354 MB → 35 MB | 2.55 → 1.78 s, 1.7 GB → 71 MB | 11.0 → 7.62 s, 6.4 GB → 115 MB |
| A filtered CSV file and a Parquet file whose columns differ, put together | 1.16 → 1.06 s, 371 MB → 418 MB | 6.29 → 5.37 s, 1.8 GB → 905 MB | 24.8 → 20.2 s, 7.0 GB → 2.8 GB |
| One CSV file, a column by a condition | 0.78 → 0.69 s, 270 MB → 147 MB | 4.64 → 3.74 s, 1.2 GB → 163 MB | 15.5 → 12.8 s, 4.2 GB → 191 MB |
| One CSV file, a group by: sum, average, count, greatest | 0.41 → 0.30 s, 248 MB → 131 MB | 2.33 → 1.57 s, 1.2 GB → 133 MB | 8.99 → 6.36 s, 3.6 GB → 133 MB |
| A Parquet file, as many groups as rows | 0.32 → 0.21 s, 204 MB → 157 MB | 1.78 → 1.25 s, 876 MB → 697 MB | 7.79 → 5.24 s, 3.5 GB → 2.2 GB |
| A Parquet file, a sum and a distinct count for 420 groups | 0.27 → 0.22 s, 207 MB → 143 MB | 1.65 → 1.20 s, 770 MB → 305 MB | 8.04 → 4.36 s, 2.9 GB → 355 MB |
| A Parquet file, a median for 100,000 groups | 0.41 → 0.24 s, 206 MB → 65 MB | 1.49 → 0.86 s, 774 MB → 239 MB | 6.09 → 3.20 s, 2.9 GB → 785 MB |
| Distinct rows of two columns | 0.55 → 0.37 s, 237 MB → 117 MB | 2.19 → 1.64 s, 1.2 GB → 119 MB | 11.9 → 6.59 s, 3.6 GB → 119 MB |
| Merge with a table of 100,000 rows, two columns expanded | 1.14 → 0.83 s, 308 MB → 197 MB | 5.31 → 4.03 s, 1.2 GB → 195 MB | 22.7 → 17.8 s, 4.4 GB → 207 MB |
| Merge with a table of a quarter of the rows, inner | 0.33 → 0.30 s, 213 MB → 218 MB | 1.58 → 1.44 s, 809 MB → 347 MB | 7.42 → 6.91 s, 3.0 GB → 576 MB |
| A table of 1,000 rows merged with the large one | 0.30 → 0.23 s, 256 MB → 107 MB | 1.60 → 0.93 s, 1.2 GB → 131 MB | 7.52 → 4.51 s, 3.7 GB → 131 MB |
| Merge, full outer | 0.64 → 0.60 s, 355 MB → 310 MB | 3.38 → 3.04 s, 1.5 GB → 439 MB | 16.7 → 14.2 s, 5.4 GB → 639 MB |
| Merge, the rows without a match | 0.55 → 0.48 s, 265 MB → 314 MB | 2.52 → 2.46 s, 1.0 GB → 412 MB | 12.9 → 11.0 s, 3.9 GB → 589 MB |
| Merge, then a group by | 0.62 → 0.37 s, 248 MB → 99 MB | 3.04 → 1.70 s, 1.2 GB → 99 MB | 18.4 → 8.29 s, 3.7 GB → 99 MB |
| First rows after a sort, Parquet | 0.18 → 0.18 s, 198 MB → 199 MB | 0.90 → 0.81 s, 770 MB → 251 MB | 5.08 → 3.43 s, 2.8 GB → 255 MB |
| First rows after a sort, CSV | 0.45 → 0.25 s, 92 MB → 99 MB | 2.00 → 0.98 s, 106 MB → 131 MB | 8.92 → 5.03 s, 106 MB → 131 MB |
| First rows after a sort, a folder | 0.50 → 0.44 s, 342 MB → 67 MB | 2.06 → 1.31 s, 1.6 GB → 35 MB | 8.68 → 5.59 s, 6.2 GB → 103 MB |
| First rows after a group by, Parquet | 0.28 → 0.12 s, 197 MB → 77 MB | 1.13 → 0.51 s, 732 MB → 131 MB | 5.35 → 2.06 s, 2.9 GB → 133 MB |
| First rows after a group by, CSV | 0.42 → 0.29 s, 246 MB → 101 MB | 2.05 → 1.43 s, 1.2 GB → 99 MB | 8.12 → 6.16 s, 3.7 GB → 123 MB |
| First rows without duplicates | 0.35 → 0.30 s, 202 MB → 205 MB | 1.18 → 0.95 s, 734 MB → 246 MB | 4.87 → 3.65 s, 2.9 GB → 260 MB |
| First rows after a merge | 0.05 → 0.04 s, 34 MB → 35 MB | 0.20 → 0.16 s, 138 MB → 151 MB | 0.87 → 0.66 s, 444 MB → 441 MB |

Every result has the same checksum before and after at 1 and 5 million rows (`sum`). Differences under a tenth say little here: a full outer merge at 20 M rows, 7 % slower in one run, takes as long as before over three, and so does an inner merge at 1 M rows (5 % in one series, 1 % in three more). No query is slower by 5 %.
What does not gain is held as before: two queries put together whose columns have other types in each keep their values until the types are known, and a group for each row is as large as the table.

Custom columns that go through a list or a table for each row (G1044, `m_rows_bench`; rates of 200 rows, four to six keywords), the same machine, one run at each size:

| Step | 1 M rows, 4 threads | 1 M rows, 1 thread | 5 M rows, 4 threads | 5 M rows, 1 thread |
|---|---:|---:|---:|---:|
| Keywords: `List.AnyTrue(List.Transform(Words, each Text.Contains(r[Note], _)))` | 1.64 → 0.13 s | 3.99 → 0.40 s | 5.23 → 0.68 s | 24.7 → 2.97 s |
| Rows that hold one of the keywords, a filter | 1.39 → 0.12 s | 4.37 → 0.35 s | 6.55 → 0.47 s | 23.2 → 1.92 s |
| The first keyword found | 1.38 → 0.14 s | 4.17 → 0.42 s | 5.46 → 0.69 s | 24.0 → 2.17 s |
| `List.MatchesAny` | 1.16 → 0.09 s | 3.44 → 0.35 s | 5.07 → 0.44 s | 20.0 → 2.17 s |
| The pieces of a text in proper case | 0.47 → 0.24 s | 1.26 → 0.72 s | 2.09 → 1.25 s | 6.27 → 4.14 s |
| The last rate before a day: `each [From] <= r[Day]` | 3.64 → 1.1 s | 12.6 → 2.57 s | 17.1 → 5.42 s | 65.0 → 11.6 s |
| Rates between two dates, added up | 4.58 → 0.83 s | 16.0 → 2.63 s | 20.8 → 4.61 s | 84.5 → 14.0 s |
| Rates of a code before a day, added up | 0.93 → 0.29 s | 2.76 → 0.95 s | 4.72 → 1.22 s | 14.1 → 4.68 s |

### The two sections above, beside 0.16.1 (2026-12-30)

The code of 0.16.1 and the same with G1044 and G1074 joined, the same two examples, a process a query, the trees in turn, on another shared cloud machine of 4 cores and 16 GB (Linux, a release build). 1 M rows: two turns of
the median of 5 runs, averaged; 5 M: two turns of 3; 20 M: one run of the eight queries asked. The "before" of the folder's lines is higher than above, where it already had the row functions of G1044. Out of memory: ended by the system at 13.9 GB.

| Query | 1 M rows | 5 M rows | 20 M rows |
|---|---:|---:|---:|
| The files of a folder (100), put together and typed | 1.07 → 0.32 s, 1.0 GB → 93 MB | 6.04 → 1.29 s, 5.0 GB → 165 MB | out of memory → 6.43 s, 515 MB |
| The same, a column computed | 1.10 → 0.32 s, 1.0 GB → 93 MB | 6.31 → 1.47 s, 5.1 GB → 197 MB | — |
| The same, a group by of 100,000 groups | 0.96 → 0.20 s, 1.0 GB → 85 MB | 5.35 → 0.71 s, 5.1 GB → 161 MB | out of memory → 3.36 s, 515 MB |
| A filtered CSV file and a Parquet file whose columns differ, put together | 0.50 → 0.48 s, 459 MB → 490 MB | 2.64 → 2.52 s, 1.8 GB → 961 MB | — |
| One CSV file, a column by a condition | 0.35 → 0.32 s, 324 MB → 199 MB | 1.88 → 1.60 s, 1.3 GB → 233 MB | 9.56 → 7.33 s, 5.2 GB → 258 MB |
| One CSV file, a group by: sum, average, count, greatest | 0.25 → 0.17 s, 248 MB → 157 MB | 1.47 → 0.83 s, 1.2 GB → 159 MB | 5.99 → 3.36 s, 3.6 GB → 162 MB |
| A Parquet file, as many groups as rows | 0.17 → 0.13 s, 215 MB → 183 MB | 1.06 → 0.87 s, 958 MB → 875 MB | — |
| A Parquet file, a sum and a distinct count for 420 groups | 0.13 → 0.12 s, 206 MB → 169 MB | 0.80 → 0.62 s, 840 MB → 283 MB | — |
| A Parquet file, a median for 100,000 groups | 0.18 → 0.12 s, 205 MB → 67 MB | 0.96 → 0.57 s, 856 MB → 287 MB | — |
| Distinct rows of two columns | 0.26 → 0.22 s, 256 MB → 153 MB | 1.78 → 1.21 s, 1.2 GB → 162 MB | — |
| Merge with a table of 100,000 rows, two columns expanded | 0.46 → 0.42 s, 386 MB → 227 MB | 2.33 → 2.15 s, 1.5 GB → 281 MB | 8.98 → 8.88 s, 5.7 GB → 258 MB |
| Merge with a table of a quarter of the rows, inner | 0.15 → 0.16 s, 219 MB → 227 MB | 0.90 → 0.88 s, 981 MB → 401 MB | — |
| A table of 1,000 rows merged with the large one | 0.19 → 0.14 s, 254 MB → 137 MB | 1.32 → 0.67 s, 1.2 GB → 163 MB | — |
| Merge, full outer | 0.32 → 0.33 s, 425 MB → 381 MB | 1.62 → 1.59 s, 1.6 GB → 521 MB | 7.16 → 6.55 s, 6.7 GB → 746 MB |
| Merge, the rows without a match | 0.31 → 0.28 s, 307 MB → 383 MB | 1.32 → 1.35 s, 1.3 GB → 459 MB | 5.72 → 5.54 s, 4.7 GB → 639 MB |
| Merge, then a group by | 0.35 → 0.24 s, 250 MB → 149 MB | 1.75 → 0.96 s, 1.2 GB → 162 MB | — |
| First rows after a sort, Parquet | 0.10 → 0.09 s, 202 MB → 207 MB | 0.48 → 0.47 s, 832 MB → 273 MB | — |
| First rows after a sort, CSV | 0.33 → 0.16 s, 106 MB → 140 MB | 1.74 → 0.76 s, 118 MB → 164 MB | — |
| First rows after a sort, a folder | 0.94 → 0.17 s, 1.0 GB → 67 MB | 6.08 → 0.71 s, 5.0 GB → 163 MB | out of memory → 2.34 s, 421 MB |
| First rows after a group by, Parquet | 0.15 → 0.06 s, 212 MB → 77 MB | 0.83 → 0.23 s, 860 MB → 99 MB | — |
| First rows after a group by, CSV | 0.25 → 0.19 s, 246 MB → 130 MB | 1.48 → 0.79 s, 1.2 GB → 152 MB | — |
| First rows without duplicates | 0.22 → 0.20 s, 246 MB → 243 MB | 0.74 → 0.64 s, 836 MB → 293 MB | — |
| First rows after a merge | 0.04 → 0.03 s, 38 MB → 41 MB | 0.13 → 0.12 s, 146 MB → 160 MB | — |

Two queries put together (`append`) are 5 % slower at 1 M rows (0.51 → 0.53 s, medians of 6 turns of 9 runs) and 5 % faster at 5 M; the inner and full merges, measured again the same way, take as long as before.
With one thread, 5 M rows, one run: the folder 7.77 → 3.63 s and 5.0 GB → 35 MB, a group by 2.84 → 1.96 s, a merge with 100,000 rows 8.09 → 5.21 s, a full outer merge 3.94 → 3.44 s, two queries put together 5.94 → 5.29 s.
The 23 results have the same checksum on both trees at 1 and at 5 million rows.

| Custom columns, 1 M rows, one run | 0.16.1 | Joined |
|---|---:|---:|
| `Rates{[Code = [Code]]}[Rate]` | 2.48 s, 0 MB | 0.35 s, 11 MB |
| Rows of a table of 200 by a code | stopped at 20 s | 0.75 s, 12 MB |
| A row between two dates | stopped at 20 s | 1.11 s, 13 MB |
| Keywords by `List.AnyTrue` | 0.97 s, 9 MB | 0.09 s, 22 MB |
| `List.MatchesAny` | 1.06 s, 13 MB | 0.09 s, 15 MB |
| The pieces of a text in proper case | 0.59 s, 39 MB | 0.19 s, 38 MB |
| After a merge, `[C]{0}?[Name]?` | 1.42 s, 26 MB | 0.30 s, 42 MB |
| Combine files: eight files | 1.41 s, 859 MB | 0.26 s, 247 MB |
| Replace values by functions of the row | 1.83 s, 640 MB | 0.10 s, 50 MB |
| Split column by a function | 1.90 s, 819 MB | 0.17 s, 41 MB |
| A record of three fields a row, then expanded | 1.24 s, 611 MB | 0.10 s, 73 MB |
| A running total by `List.Generate` | stopped at 20 s | 1.40 s, 152 MB |

### Steps past the memory (2026-12-31)

G50, G1074. `cargo run --release -p bicraft-data --example m_stream_bench`, Linux, 4 cores, 16 GB, 20,000,000 rows of seven columns (a Parquet file; the merges with 5,000,000 rows of a CSV file); one run each, the rows given to the load and dropped. *Before*: 0.16.2 as joined on this day.
*2 GB*: `BICRAFT_MEMORY_LIMIT=2G`. The peak is that of the process, over what it held.

| Query | Before | After | After, 2 GB allowed |
|---|---:|---:|---:|
| sort by a number, then an id | 6.3 s, 4.1 GB | 6.8 s, 4.3 GB | 9.8 s, 0.81 GB |
| sort by two texts | 6.6 s, 4.1 GB | 6.7 s, 4.3 GB | 10.4 s, 0.79 GB |
| rows from the last to the first | 5.1 s, 5.2 GB | 4.7 s, 5.6 GB | 7.2 s, 0.30 GB |
| rank | not run | not run | 10.5 s, 0.71 GB |
| fill upwards | 6.1 s, 4.7 GB | 6.3 s, 4.8 GB | 8.8 s, 0.34 GB |
| pivot of 20,000,000 rows | 5.6 s, 3.2 GB | 5.9 s, 3.2 GB | 10.8 s, 1.0 GB |
| 20,000,000 groups, a median and a list of texts | 13.2 s, 4.8 GB | 14.3 s, 4.9 GB | 20.8 s, 0.74 GB |
| 20,000,000 groups, a sum and a count | 3.4 s, 2.8 GB | 4.1 s, 3.0 GB | 7.6 s, 0.44 GB |
| duplicates removed, 20,000,000 keys | 7.1 s, 1.1 GB | 8.0 s, 1.1 GB | 12.8 s, 0.61 GB |
| `Table.Join`, full outer | 6.2 s, 6.6 GB | 7.7 s, 6.7 GB | 16.8 s, 1.1 GB |
| merge, full outer, expanded | not run | not run | 6.8 s, 0.72 GB |

One run moves by a tenth or more on this machine: asked again twice in turn, the three furthest apart gave 3.9 and 4.2 s before for 4.0 and 4.7 after (sum and count), 13.6 and 14.3 for 14.3 and 14.0 (median), 8.3 and 8.5 for 7.8 and 7.4 (`Table.Join`). A checksum of every value with its row,
taken of nine of these queries on the 20,000,000 rows, is the same before and with 2 GB allowed; the rank has no such witness at that size.

At 1,000,000 rows, seven runs each, sixteen queries: from 6 % less time to 4 % more, but for the sum and count by 1,000,000 groups, 0.127 → 0.137 s. Nothing goes to the disk there.

## Models of many objects (2026-12-24)

Many tables, measures and visuals, no rows (G540). `wide_bench` runs the everyday acts one by one and
prints each one's time, its peak of memory and how many names it read to find tables and measures:

```text
cargo run --release -p bicraft-engine --example wide_bench -- wide|hub|flakes SCALE DIR [ACT…]
```

- **wide**: 400 tables, 6,000 columns, 5,000 measures (each calls the two before it, up to 40 deep), 900
  relationships, 60 roles, 120 calculation items, 12 languages, 150 pages of 40 visuals;
- **hub**: 5 tables of 1,200 columns, 8,000 measures in one of them, all reading one, 60 pages of 20 visuals;
- **flakes**: 1,600 tables of 4 columns in chains, 40 perspectives, 800 measures, 4 pages of 300 visuals.

Measured on Linux, 4 cores, a release build without LTO, one run, the three shapes at the same time, before
and after the corrections. Saving a new PBIX is compared at a quarter of the size (100 tables for `wide`):
what it took before followed the square of the objects.

| Act | wide | hub | flakes |
|---|---:|---:|---:|
| New PBIX, a quarter of the size | 24.5 → 2.0 s | 14.4 → 0.8 s | 43.9 → 1.2 s |
| New PBIX, full size (after) | 9.1 s | 4.6 s | 8.0 s |
| Edited PBIX saved (after) | 7.3 s | 3.8 s | 3.5 s |
| Report check | 6.7 → 1.9 s | 2.9 → 0.4 s | 5.7 → 0.5 s |
| Open the project | 0.7 s | 0.2 s | 0.2 s |
| Save it after an edit | 0.7 s | 0.2 s | 0.2 s |
| Validate the model | 0.15 s | 0.14 s | 0.07 s |
| Best practices | 9.1 s | 1.8 s | 1.6 s |
| Rename a measure used everywhere, then undo | 0.47 s, 0.22 s | 0.27 s, 0.05 s | 0.14 s, 0.05 s |
| Compare two versions, merge three | 2.2 s, 5.6 s | 0.8 s, 2.8 s | 0.6 s, 1.7 s |
| Peak memory of the whole run (after) | 2.7 GB | 1.2 GB | 1.3 GB |

The rows without an arrow were not changed: from a quarter of the size to the whole they take 3 to 7 times
as long. In the app (a test build, whose interface is not optimised), a frame at rest takes 7 to 47 ms on the
three full shapes, a frame after a key typed in the Data pane's search 48 to 165 ms, and a frame of the Model
view 4 to 41 ms (means); from a quarter to the whole each grows at most about as the objects do.

## Large files on a small machine (2026-12-24)

G506. `cargo xtask small-machine gen` writes the data (the engine bench's star schema at 1, 10 and 30 M rows; a
table of 500 columns and 100,000 rows; a million texts of 100 to 500 characters, nearly all distinct), and
`small-machine run` runs `bicraft-cli` on it, each operation in a fresh process of its own memory cgroup
(swap left out) on so many cores. An operation ends, is refused with its own message, or is killed by the kernel.

- **load**: the CSV files into a PBIX; **query**: five queries for the star (totals, a matrix, the best 501 of up
  to 3 M customers, a row-by-row product, the best 100 rows of the sales), three for the others; **export**: a
  visual's data to CSV; **pdf**: the report, 22 pages for the star; **save**: one more measure; **column**: one
  more calculated column; **project**: the PBIX to a PBIP with its data.
- A shared virtual machine of 4 cores and 16 GB, Linux, release builds without link-time optimization, one run
  each. *1 GB* is 1 GB of memory and one core, *2 GB* is 2 GB and two cores, *No limit* the whole machine.
  *Before* is the tree before this work.

| 1 M rows | 1 GB, before | 1 GB | 2 GB | No limit, before | No limit |
|---|---:|---:|---:|---:|---:|
| load | – | 0.97 s, 170 MB | 0.57 s, 233 MB | 0.40 s, 320 MB | 0.36 s, 289 MB |
| open | – | 0.06 s, 25 MB | 0.04 s, 26 MB | 0.03 s, 30 MB | 0.03 s, 27 MB |
| query | – | 0.42 s, 113 MB | 0.24 s, 109 MB | 0.85 s, 238 MB | 0.17 s, 116 MB |
| export | – | 0.48 s, 83 MB | 0.39 s, 86 MB | 0.39 s, 87 MB | 0.38 s, 88 MB |
| pdf | – | 2.5 s, 127 MB | 2.2 s, 125 MB | 1.9 s, 132 MB | 2.2 s, 132 MB |
| save | – | 0.41 s, 88 MB | 0.23 s, 110 MB | 0.20 s, 174 MB | 0.17 s, 135 MB |
| column | – | 1.2 s, 116 MB | 0.81 s, 135 MB | 0.78 s, 186 MB | 0.73 s, 163 MB |
| refresh | – | 0.83 s, 159 MB | 0.54 s, 221 MB | 0.43 s, 347 MB | 0.38 s, 308 MB |
| project | – | 0.07 s, 43 MB | 0.05 s, 43 MB | 0.06 s, 43 MB | 0.05 s, 43 MB |

| 10 M rows | 1 GB, before | 1 GB | 2 GB | No limit, before | No limit |
|---|---:|---:|---:|---:|---:|
| load | 5.7 s, 859 MB | 6.2 s, 525 MB | 3.8 s, 625 MB | 2.3 s, 1067 MB | 2.1 s, 674 MB |
| open | 0.08 s, 30 MB | 0.10 s, 29 MB | 0.07 s, 25 MB | 0.04 s, 31 MB | 0.04 s, 28 MB |
| query | **killed** | 3.6 s, 613 MB | 1.6 s, 600 MB | 10.4 s, 1852 MB | 0.96 s, 591 MB |
| export | 1.5 s, 198 MB | 1.5 s, 200 MB | 1.3 s, 224 MB | 0.84 s, 236 MB | 0.93 s, 238 MB |
| pdf | 4.9 s, 439 MB | 5.2 s, 442 MB | 4.4 s, 468 MB | 4.4 s, 477 MB | 3.6 s, 485 MB |
| save | 2.3 s, 575 MB | 2.3 s, 274 MB | 1.3 s, 291 MB | 1.0 s, 590 MB | 0.80 s, 328 MB |
| column | 8.8 s, 836 MB | 9.7 s, 330 MB | 6.4 s, 327 MB | 6.8 s, 840 MB | 6.0 s, 381 MB |
| refresh | 5.3 s, 889 MB | 5.9 s, 634 MB | 4.0 s, 741 MB | 2.5 s, 1143 MB | 2.1 s, 811 MB |
| project | 0.15 s, 133 MB | 0.20 s, 133 MB | 0.14 s, 134 MB | 0.14 s, 134 MB | 0.13 s, 131 MB |

| 30 M rows | 1 GB, before | 1 GB | 2 GB | No limit, before | No limit |
|---|---:|---:|---:|---:|---:|
| load | **killed** | refused, 2.6 s, 278 MB | 11.8 s, 1398 MB | 8.3 s, 2538 MB | 6.6 s, 1449 MB |
| open | 0.12 s, 30 MB | 0.11 s, 31 MB | 0.07 s, 29 MB | 0.05 s, 33 MB | 0.04 s, 29 MB |
| query | **killed** | refused, 4.5 s, 559 MB | refused, 2.1 s, 704 MB | 36.7 s, 5210 MB | 2.9 s, 1415 MB |
| export | 3.7 s, 487 MB | 5.1 s, 490 MB | 3.2 s, 525 MB | 2.5 s, 522 MB | 2.4 s, 533 MB |
| pdf | 12.8 s, 931 MB | 15.0 s, 908 MB | 10.0 s, 986 MB | 7.4 s, 1166 MB | 7.2 s, 1099 MB |
| save | **killed** | 7.2 s, 773 MB | 3.9 s, 791 MB | 2.8 s, 1748 MB | 2.4 s, 828 MB |
| column | **killed** | refused, 16.9 s, 751 MB | 19.7 s, 874 MB | 20.0 s, 2540 MB | 18.0 s, 932 MB |
| refresh | **killed** | refused, 2.0 s, 749 MB | refused, 2.6 s, 903 MB | 7.7 s, 2929 MB | 7.5 s, 1930 MB |
| project | 0.36 s, 351 MB | 0.43 s, 352 MB | 0.39 s, 352 MB | 0.31 s, 351 MB | 0.33 s, 352 MB |

| 500 columns × 100,000 rows | 1 GB, before | 1 GB | 2 GB | No limit, before | No limit |
|---|---:|---:|---:|---:|---:|
| load | **killed** | refused, 9.8 s, 871 MB | 16.4 s, 1346 MB | 16.2 s, 2613 MB | 11.9 s, 1454 MB |
| open | 0.25 s, 59 MB | 0.21 s, 59 MB | 0.17 s, 57 MB | 0.15 s, 59 MB | 0.14 s, 57 MB |
| query | 1.7 s, 449 MB | 1.6 s, 449 MB | 1.6 s, 479 MB | 1.7 s, 483 MB | 1.7 s, 453 MB |
| export | 0.31 s, 71 MB | 0.31 s, 73 MB | 0.31 s, 74 MB | 0.23 s, 71 MB | 0.23 s, 75 MB |
| pdf | 0.58 s, 107 MB | 0.41 s, 112 MB | 0.40 s, 112 MB | 0.38 s, 110 MB | 0.33 s, 110 MB |
| save | **killed** | 5.3 s, 540 MB | 3.1 s, 559 MB | 2.1 s, 1148 MB | 1.9 s, 593 MB |
| column | **killed** | 5.8 s, 641 MB | 3.7 s, 656 MB | 2.8 s, 1218 MB | 2.4 s, 676 MB |
| refresh | **killed** | refused, 3.1 s, 779 MB | 17.4 s, 1469 MB | 16.6 s, 2771 MB | 12.7 s, 1481 MB |
| project | 0.32 s, 229 MB | 0.34 s, 230 MB | 0.31 s, 230 MB | 0.31 s, 229 MB | 0.29 s, 230 MB |

| 1 M long texts | 1 GB, before | 1 GB | 2 GB | No limit, before | No limit |
|---|---:|---:|---:|---:|---:|
| load | **killed** | refused, 2.2 s, 483 MB | 10.8 s, 1413 MB | 10.1 s, 2474 MB | 9.1 s, 1547 MB |
| open | 0.06 s, 21 MB | 0.06 s, 27 MB | 0.05 s, 28 MB | 0.04 s, 27 MB | 0.03 s, 22 MB |
| query | **killed** | 6.5 s, 686 MB | 6.3 s, 841 MB | 6.2 s, 1339 MB | 6.1 s, 930 MB |
| export | 0.58 s, 244 MB | 0.55 s, 246 MB | 0.60 s, 429 MB | 0.47 s, 423 MB | 0.48 s, 425 MB |
| pdf | 1.8 s, 277 MB | 1.6 s, 280 MB | 1.6 s, 438 MB | 1.3 s, 431 MB | 1.3 s, 434 MB |
| save | 6.1 s, 662 MB | 4.8 s, 320 MB | 2.8 s, 340 MB | 2.0 s, 690 MB | 1.8 s, 381 MB |
| column | 9.5 s, 983 MB | 6.1 s, 460 MB | 4.3 s, 468 MB | 3.8 s, 986 MB | 3.0 s, 492 MB |
| refresh | **killed** | refused, 1.5 s, 593 MB | 11.8 s, 1527 MB | 11.1 s, 2689 MB | 9.6 s, 1648 MB |
| project | 0.14 s, 116 MB | 0.14 s, 117 MB | 0.14 s, 117 MB | 0.13 s, 116 MB | 0.11 s, 118 MB |

"–": not measured.

- **Nothing is killed.** Under 1 GB, 13 operations were. What does not fit in three quarters of the memory is
  refused: a load or a refresh from the first sixteenth of its CSV file when its rows cannot fit, else before it
  encodes them, and never once it writes.
- **Less memory everywhere.** Without a limit, at 30 M rows, a save goes from 1,748 to 828 MB, a load from 2,538 to
  1,449 MB, a refresh from 2,929 to 1,930 MB and a calculated column from 2,540 to 932 MB; the wide table and the
  long texts take about half as much to load. The queries' 5.2 GB and 37 s were one `TOPN` over the whole table.
- **On the tree where the four lots of 2026-12-24 are joined** (development build), the operations on the 30 M rows and on
  the long texts end the same way with 1 GB and one core, and the loads, saves, calculated columns and refreshes with
  2 GB and two cores: none killed. A load of the 30 M rows peaks at 1,402 MB. Only the project takes more than above, 686 MB
  ([G506](../gaps-open.md#g506-large-files-on-a-machine-with-little-memory-2026-12-24)).
- **On a large machine nothing is slower.** The 22 bench queries at 10 M rows, three interleaved rounds: the
  sum of the cold times 418 ms before and 409 ms after, of the warm ones 34 ms both. Loading, refreshing and
  saving 10 and 30 M rows, medians of interleaved runs: the same times within their spread (a load of 30 M rows
  8.2 s [7.8–8.5] before, 7.7 s [7.3–8.1] after).

## A refresh from four sources (2026-12-24)

G736, branch `claude/refresh-twice-as-fast`. Three tables unlike each other (`sources_gen`, `crates/engine/examples`):
`texts` (7 columns, two of texts nearly all different, one of a fifth as many), `decimals` (10 columns: amounts, rates,
two measures of 17 digits, all different) and `wide` (30 columns of few values, some mostly blank), each as a CSV and a
Parquet file, a SQLite file, and a table of a PostgreSQL server on the same machine. `refresh_bench` refreshes a PBIX from
the source to the file written and checked: `First rows` into a file whose table is empty, `Same rows` over a file that
holds them already. A shared virtual machine of 4 cores and 16 GB, Linux; the build before and this one by turns, both
with the engine crate alone less optimised than a release and the others without link-time optimisation. The PostgreSQL
server takes its share of the four cores.

1 M rows, medians of three runs:

| Table | First rows | of it, loading | Peak memory | Same rows |
|---|---:|---:|---:|---:|
| `texts`, CSV | 2.24 → 1.97 s (×1.1) | 0.46 → 0.42 s | 946 → 986 MB | 2.83 → 1.95 s (×1.5) |
| `texts`, Parquet | 2.34 → 2.07 s (×1.1) | 0.40 → 0.36 s | 960 → 938 MB | 2.75 → 2.03 s (×1.4) |
| `texts`, PostgreSQL | 3.53 → 2.23 s (×1.6) | 1.50 → 0.62 s | 726 → 751 MB | 4.07 → 2.16 s (×1.9) |
| `texts`, SQLite | 3.58 → 2.18 s (×1.6) | 1.64 → 0.53 s | 948 → 931 MB | 3.94 → 2.12 s (×1.9) |
| `decimals`, CSV | 2.04 → 1.77 s (×1.2) | 0.42 → 0.41 s | 844 → 909 MB | 2.59 → 1.61 s (×1.6) |
| `decimals`, Parquet | 1.88 → 1.67 s (×1.1) | 0.31 → 0.34 s | 856 → 853 MB | 2.38 → 1.50 s (×1.6) |
| `decimals`, PostgreSQL | 2.95 → 2.05 s (×1.4) | 1.24 → 0.75 s | 628 → 677 MB | 2.96 → 2.00 s (×1.5) |
| `decimals`, SQLite | 2.76 → 1.83 s (×1.5) | 0.99 → 0.49 s | 828 → 848 MB | 3.18 → 1.72 s (×1.8) |
| `wide`, CSV | 0.91 → 0.87 s (×1.0) | 0.31 → 0.36 s | 503 → 537 MB | 1.37 → 1.07 s (×1.3) |
| `wide`, Parquet | 0.83 → 0.75 s (×1.1) | 0.22 → 0.21 s | 505 → 514 MB | 1.22 → 0.83 s (×1.5) |
| `wide`, PostgreSQL | 2.61 → 2.48 s (×1.1) | 1.97 → 1.82 s | 385 → 434 MB | 3.48 → 2.90 s (×1.2) |
| `wide`, SQLite | 3.12 → 1.39 s (×2.3) | 2.43 → 0.84 s | 554 → 535 MB | 3.66 → 1.70 s (×2.2) |

10 M rows, one run of each (runs differ by a tenth or so, peaks too):

| Table | First rows | of it, loading | Peak memory | Same rows |
|---|---:|---:|---:|---:|
| `texts`, CSV | 29.4 → 25.8 s (×1.1) | 6.0 → 5.7 s | 5,671 → 5,794 MB | 36.0 → 22.9 s (×1.6) |
| `texts`, Parquet | 29.9 → 22.7 s (×1.3) | 4.9 → 4.6 s | 5,614 → 5,554 MB | 32.8 → 21.7 s (×1.5) |
| `texts`, PostgreSQL | 41.6 → 26.0 s (×1.6) | 17.9 → 7.5 s | 5,236 → 5,796 MB | 45.5 → 23.3 s (×1.9) |
| `texts`, SQLite | 41.7 → 23.2 s (×1.8) | 17.8 → 6.1 s | 5,405 → 5,974 MB | 45.2 → 20.8 s (×2.2) |
| `decimals`, CSV | 20.2 → 18.0 s (×1.1) | 5.0 → 4.8 s | 4,393 → 4,337 MB | 23.3 → 16.5 s (×1.4) |
| `decimals`, Parquet | 20.1 → 18.5 s (×1.1) | 4.1 → 4.0 s | 4,383 → 4,374 MB | 26.6 → 15.4 s (×1.7) |
| `decimals`, PostgreSQL | 27.2 → 24.6 s (×1.1) | 10.9 → 9.4 s | 4,152 → 4,291 MB | 32.6 → 22.1 s (×1.5) |
| `decimals`, SQLite | 30.3 → 21.1 s (×1.4) | 12.7 → 7.0 s | 5,064 → 4,979 MB | 31.4 → 19.2 s (×1.6) |
| `wide`, CSV | 9.2 → 8.2 s (×1.1) | 3.6 → 3.6 s | 1,543 → 1,529 MB | 12.1 → 8.2 s (×1.5) |
| `wide`, Parquet | 8.0 → 7.1 s (×1.1) | 2.1 → 2.2 s | 2,000 → 1,998 MB | 10.2 → 6.8 s (×1.5) |
| `wide`, PostgreSQL | 30.6 → 29.9 s (×1.0) | 25.0 → 25.3 s | 1,554 → 1,460 MB | 32.2 → 23.3 s (×1.4) |
| `wide`, SQLite | 30.6 → 12.7 s (×2.4) | 24.6 → 8.2 s | 3,675 → 3,590 MB | 33.6 → 11.9 s (×2.8) |

- **Same tables.** The column files are the same byte for byte in the 24 cases; the PBIX is 0.03 % smaller to 0.06 % larger,
  its compression looking for fewer matches.
- **Halved** only from SQLite: the wide table, and the texts over the same rows at 10 M. A first load of a CSV
  or Parquet file takes 4 to 25 % less: loading was fast already, and encoding and compressing keep the four cores
  busy most of the time.
- **Where the time was.** Before anything was read, a refresh decompressed the whole stored part on one thread, up to three
  times, for the times of its last refresh; no phase counted it. It then compared every new file whole with the bytes at its
  place. A type step sent each SQLite value through the evaluator. Texts of SQLite and PostgreSQL tables were allocated
  one by one and looked up twice. Sorting 10 M texts asked the system for its number of cores at each small
  sort, which reads several files.
- **On one thread still.** Reading a CSV or SQLite file from the disk; taking the rows from a server's connection; coding the
  widest column (its distinct values looked up in order) and the end of its encoding (its hierarchy's lists);
  the metadata; comparing the new files with the stored ones, though they are decompressed on several; writing
  the package. Reading blocks of a file, decoding a server's rows, segments, dictionary pages, sorting, compressing and its check
  run on every core.
- **Memory** is within the spread of the runs, but for the texts of PostgreSQL and SQLite at 10 M rows, whose peak was a tenth
  higher in the one run made.
- **The wide PostgreSQL table** loads as fast as the server sends it: reading its rows and dropping them takes as long.

## Writes that do not hold the backup (2026-12-24)

G438 and G439, branch `claude/memory-left`. The star of `cargo xtask small-machine gen --rows 30000000` (a file of
319 MiB) and that of 1 M rows; a shared virtual machine of 4 cores and 16 GB, Linux, release builds, the build before
and this one by turns, medians of three runs (two for the calculated column), peak resident memory of the process.

| 30 M rows, no limit | Before | After |
|---|---:|---:|
| save after adding a measure | 2.80 s, 818 MB | 0.65 s, 384 MB |
| add a calculated column and save | 19.5 s, 924 MB | 17.9 s, 580 MB |
| refresh every table | 10.9 s, 1,834 MB | 8.5 s, 1,387 MB |

| 30 M rows, a limit (four cores, one run; 2 GB: two after) | Before | After |
|---|---:|---:|
| save, 600 MB | refused | 0.81 s, 384 MB |
| save, 1 GB | 2.63 s, 816 MB | 0.61 s, 386 MB |
| calculated column, 1 GB | refused after 18.8 s | 17.0 s, 573 MB |
| refresh, 2 GB | refused | 9.3 s, 1,430 MB |

- At 1 M rows a save goes from 0.19 s and 135 MB to 0.16 s and 67 MB, a refresh from 0.54 s and 302 MB to 0.49 s and
  267 MB. A load is not changed (6.4 and 6.2 s, one run).
- A save holds the new part (319 MiB) and little else. A refresh still holds the rows of all the tables: with 1.5 GB
  it is refused, from the first rows of its file.
- A table visual of the customers under a top N filter, the 5 best of 3 M: 1.48 s and 618 MB, the 5 rows `TOPN` gives. Before,
  3.13 s and 719 MB for the 2,999,862 customers, the filter left out.
- `CALCULATE` under a condition on the amounts, and under one on the 3 M customer keys: 1.42 s and 553 MB instead of
  2.29 s and 1,254 MB; under `BICRAFT_MEMORY_LIMIT=300M` it answers, where the index of the values (452 MB) was refused.
- The five queries of the star take the same time and memory (4.0 and 4.1 s; 1,376 and 1,370 MB).
- The build before reads the saved and the refreshed files, with the same answers to four queries.

## One table at a time (2026-12-24)

G438, branch `claude/refresh-in-little-memory`. A refresh and a load encode each table once its rows are there and let
go of them, and hold a row's code in the bits it needs. `cargo xtask small-machine gen` writes six unlike data sets: the star
of 3 and of 30 M rows (`--rows`), 60 tables of 100,000 rows (`--many 60`), one of 30 M rows and two columns (`--long 30000000`),
one of 200 columns and 200,000 rows (`--wide 200 --wide-rows 200000`) and one of 500,000 long texts (`--texts 500000`). A shared
virtual machine of 4 cores and 16 GB, Linux, release builds without link-time optimization, `small-machine run`.

**With memory** (no limit, four cores; the build before and this one by turns, medians of two to five runs; peak resident
memory):

| Data | Load, before | Load | Refresh, before | Refresh |
|---|---:|---:|---:|---:|
| star, 30 M rows | 7.78 s, 1398 MB | 8.09 s, 1026 MB | 8.21 s, 1365 MB | 8.16 s, 1136 MB |
| star, 3 M rows | 0.83 s, 453 MB | 0.78 s, 394 MB | 0.94 s, 311 MB | 0.95 s, 379 MB |
| 60 tables | 4.16 s, 1129 MB | 4.05 s, 843 MB | 8.07 s, 1137 MB | 8.24 s, 1064 MB |
| long and narrow, 30 M rows | 2.55 s, 542 MB | 2.22 s, 477 MB | 2.30 s, 456 MB | 2.18 s, 453 MB |
| 200 columns | 2.92 s, 845 MB | 2.72 s, 756 MB | 3.62 s, 754 MB | 3.38 s, 738 MB |
| long texts | 2.55 s, 632 MB | 2.45 s, 651 MB | 2.97 s, 699 MB | 2.93 s, 633 MB |

**In a container of 1 GB, one core** (one run each; this build's, but for the star's, were made
before its last change, to the check of number columns):

| Data | Load, before | Load | Refresh, before | Refresh |
|---|---:|---:|---:|---:|
| star, 30 M rows | refused, 3.2 s | 19.9 s, 886 MB | refused, 3.3 s | 13.8 s, 902 MB |
| 60 tables | **killed** | 12.6 s, 790 MB | 14.7 s, 929 MB | 12.7 s, 780 MB |
| long and narrow, 30 M rows | 7.0 s, 469 MB | 6.6 s, 380 MB | 5.2 s, 439 MB | 5.2 s, 416 MB |
| 200 columns | 10.8 s, 775 MB | 11.8 s, 699 MB | 7.9 s, 678 MB | 6.1 s, 748 MB |
| long texts | 6.9 s, 577 MB | 7.0 s, 611 MB | 5.8 s, 762 MB | 6.3 s, 668 MB |

- **Times are the same** within the spread of the runs, but for the time a machine takes when others share it.
- **30 M rows in 1 GB**: the refresh went through nine times of nine, its peak between 902 and 1,014 MB: there is little room
  left. Under 900 MB it is refused from the first rows of its file. With less memory the other sets are refused too, none
  killed: the 60 tables at 750 MB, the long table at 300.
- **What is held in fact is less than the peak says.** With `MALLOC_MMAP_THRESHOLD_=1048576`, which has glibc give back
  the blocks over 1 MiB, the refresh of 3 M rows peaked at 163 MB (346 without) and that of the 60 tables at 668 (1,004 without)
  ([G439](gaps-done.md#g439-memory-a-limit-does-not-count-2026-12-23-closed-2027-01-01)): why the refresh of 3 M rows shows no gain above.
- **What made a refresh slower on the way**: the files a refresh writes again unchanged are compared with the stored ones, whose
  blocks are decompressed on every thread only when enough of them are asked for at once.

**Joined to the newer code** (branch `claude/join-the-refresh`). `lead-merge-1224b` at a2275e24, which has the faster refresh and
the loaded columns of one, two or four bytes a row, and the same with this work, by turns; the star, medians of five runs
(three for the 200 columns, two in 1 GB, one at 30 M rows), same kind of machine and build:

| Data | Load, before | Load | Refresh, before | Refresh |
|---|---:|---:|---:|---:|
| 1 M rows | 0.50 s, 302 MB | 0.50 s, 294 MB | 0.46 s, 189 MB | 0.49 s, 211 MB |
| 10 M rows | 2.86 s, 591 MB | 2.90 s, 568 MB | 2.17 s, 537 MB | 2.36 s, 558 MB |
| 200 columns, 200,000 rows | 3.50 s, 814 MB | 3.52 s, 825 MB | 3.50 s, 697 MB | 3.75 s, 652 MB |
| 10 M rows, 1 GB and one core | 8.25 s, 432 MB | 7.21 s, 407 MB | 5.14 s, 423 MB | 5.65 s, 409 MB |
| 30 M rows, 1 GB and one core | refused | 25.2 s, 888 MB | refused | 15.6 s, 889 MB |

- **What it is for is the memory limit**: 30 M rows go through in 1 GB. A star has one large table, so without a limit its peak
  hardly moves.
- **The refresh of 10 M rows** took 0.2 s more in these runs, always the second of each pair. Nine more pairs with the command
  alone, in both orders, gave 2.08 s before and 2.15 s after, within the spread of the runs (1.97 to 2.24).
- **Row codes packed by blocks or of one, two or four bytes** (10 M codes, a program of the two modules alone): the packed ones take
  5 to 28 MB for 10 to 40, and 1 to 2 ns more a row to add and 1 to 2 to read. The packed ones are kept.
- **Found by these measures and corrected**: a new `.pbix` keeps its `DataModel` in the file, and the times of its rows were then read by
  decompressing it whole on one thread, 1.1 s of a load of 10 M rows.

## A report of a hundred pages (2026-12-24)

100 pages, 2,170 visuals (60 on every tenth page), 40 slicer groups synced (four over every page), 300
bookmarks, 1,500 measures in folders, groups inside groups, pictures and a table of many rows on every page
(G594), over three models: `star` (a fact and four dimensions), `flat` (one table of 62 columns) and `chains`
(eight facts, 24 tables in chains, half of them filtering both ways). `SCALE` multiplies the pages, the
bookmarks and the measures; `BICRAFT_TURNS` the pages turned at the end:

```text
cargo run --release -p bicraft-engine --example many_pages -- star|flat|chains SCALE DIR [ACT…]
```

Measured on Linux, 4 cores, 16 GB, a release build without LTO, one run, nothing else running but for the two
rows marked. The report of the column "before" is the one that version wrote.

| Act | star, before | star | flat | chains |
|---|---:|---:|---:|---:|
| Make the report command by command (before: three at once) | 332 s | 1.9 s | 1.8 s | 2.2 s |
| Size of the project on disk, bookmarks included | 83 MB | 3.7 MB | | |
| Open the project | 816 ms | 69 ms | 66 ms | 71 ms |
| First page with its data | 469 ms | 346 ms | 1,545 ms | 359 ms |
| Turn a page | 2,178 ms | 285 ms | 296 ms | 316 ms |
| Click a slicer synced over every page | 1,796 ms | 250 ms | 254 ms | 284 ms |
| Move a visual | 843 ms | 6 ms | 9 ms | 12 ms |
| Undo | none left | 23 ms | 26 ms | 28 ms |
| Undo steps kept, of 14 or more made | 5 | 14 | 14 | 14 |
| Save as PBIP, save again | 4,466, 2,538 ms | 541, 250 ms | 465, 232 ms | 478, 245 ms |
| Save as PBIX, save again | 5,516, 4,207 ms | 579, 368 ms | 1,782, 369 ms | 657, 383 ms |
| Every page to PDF | 3,679 ms | 2,320 ms | 2,999 ms | 1,793 ms |
| Memory at the end of all this | 4,709 MB | 376 MB | 501 MB | 373 MB |

- **What grew faster than the report**: each bookmark held the state of every page, so the bookmarks grew with
  bookmarks × pages and were most of what was copied, compared and saved; each undo step kept a copy of
  the whole report; each visual of a snapshot read every page to find the drillthrough and tooltip pages; the
  list of the bookmarks looked each one up among all.
- **From 25 to 100 pages** every act of a reader now takes 2 to 6 times as long. Edits, 1 to 6 ms at 25 pages, take
  up to 8 times: each compares the report with the last step. Making the report, a command at a time, takes 14
  times as long, for four times the commands.
- **400 pages turned** (an hour, one every nine seconds): 277 MB resident after 100, 200, 300 and 400.
- **A server**, `cargo xtask load` with viewers that ask for the page and click slicers (`--mix state=3,interact=2`):
  with one viewer a page takes 1,818 → 403 ms (median); with ten at once 4,475 → 888 ms, and the server's peak
  goes from 13.4 to 2.3 GB.
- **The window** (`BICRAFT_FRAME_FILE=…/Many.pbip`, the test `frames_of_a_file`, in release; another build was
  running): a frame takes 1.4 ms at 25 pages and 2.5 ms at 100, a page 203 and 654 ms from the click to its
  drawing.

A page turned still describes the whole report
([G594](../gaps-open.md#g594-a-report-of-a-hundred-pages-what-is-left-2026-12-24)). A project saved with bookmarks
of every page keeps them until each is updated: opened by this version, the report of the column "before" opens in 433 ms, turns a
page in 425 ms and is saved in 3.0 s.

## A measure for each row of a large table (2026-12-24)

The 180 measures of twelve unlike businesses ([dax-oracle.md](dax-oracle.md)), each as one visual on a page, results
cleared before each, before and after the shared passes of
[G643](gaps-done.md#g643-a-measure-for-each-row-of-a-large-table-2026-12-24-closed-2026-12-31). Linux, 4 cores, a release build without LTO,
one run. Every answer given is DuckDB's, before and after.

| Rows of the largest table | Refused | 1 s and more | Under a second |
|---|---:|---:|---:|
| 10,000 | 2 → 0 | 7 → 0 | 171 → 180 |
| 100,000 | 17 → 0 | 3 → 0 | 160 → 180 |
| 1,000,000 | 27 → 1 | 2 → 13 | 151 → 166 |

Those of 1 s and more at 1,000,000 rows were refused before, but for claims, Claims (2.4 → 1.5 s). At that size, after, on the page
and as a query alone; the query took over 30 s before unless a time is given:

| Measure | Page | Query |
|---|---:|---:|
| stays, Readmissions (four levels of totals) | 6.6 s | 2.0 s |
| marks, Pupils Passing | 4.2 s | 13.3 → 1.9 s |
| calls, Called Again | 2.4 s | 2.5 s |
| marks, Pupils by Band | 2.2 s | 0.8 s |
| claims, Loss Ratio | 1.7 s | 0.6 s |
| building, Progress | 1.2 s | 0.5 s |
| lots, Stock Value | 0.9 s | 0.5 s |
| sessions, Exit Rate | 0.5 s | – |
| lots, Lots below Zero | 0.04 s | – |
| ledger, First Digits | refused | 7.4 → 7.7 s |

A calculated column, "the previous end of the same customer" over 100,000 rows, adds under 0.1 s to an import and a save; it was
refused after 120 s before.

**What does not use it.** The unseen-data bench, seeds 421907 and 915363 (neither used while developing), fourteen models at the
three sizes: the 2,142 questions both engines answer have the same answers. On seed 421907 at 1,000,000 rows, three runs of
each engine by turns, the median ratio of the 360 times is 1.02, and the
models' totals move both ways (0.88 to 1.20). The one question slower in each of those runs, a running total over 2,191 days, takes the same time in five more turns and 0.1 % more
instructions. One measure of the businesses is slower: lots, Next Expiry at 100,000 rows, 0.06 → 0.09 s (0.6 → 0.4 s at
1,000,000).

## Measures nested deep (2026-12-24)

Measures `M0` to `Mn`, each reading the one or two before it (G541), over 12 rows: what is measured is the nesting,
not the data. `deep_bench` prints the time and the answer of each act, on a thread of 1 MiB:

```text
cargo run --release -p bicraft-engine --example deep_bench -- every|KIND LEVELS [ACT…]
```

Measured on Linux, 4 cores, a test build (`opt-level` 1), one run: a query of the last measure, then a table visual
of it by three groups, in milliseconds.

| Each level | 60: query, visual | 200: query, visual | 1,000: query, visual |
|---|---:|---:|---:|
| `[a] + n` | 6, 15 | 6, 20 | 15, 47 |
| `[a] - [b] + n` | 3, 7 | 5, 14 | 17, 50 |
| the same with variables | 4, 9 | 8, 22 | 34, 94 |
| the same with `IF` | 3, 9 | 6, 19 | 26, 76 |
| the same through a user-defined function | 5, 12 | 12, 31 | 55, 148 |
| `CALCULATE([a], T[k] = …)` | 3, 10 | 8, 24 | 32, 105 |
| two `CALCULATE` with two filters | 6, 21 | 16, 57 | 79, 280 |
| `ALL` and `KEEPFILTERS` | 12, 33 | 37, 99 | 210, 715 |
| a calculation item | 4, 13 | 10, 33 | 45, 162 |
| `SUMX(VALUES(…), [a]) - [b]` | 6, 12 | 14, 30 | 69, 148 |
| `MAXX(ALL(…), [a]) - [b]` | 7, 17 | 17, 40 | 86, 183 |

Before, none was evaluated past 24 levels, and at 20 the `MAXX` was stopped at the query's 30 s. At 1,000 levels the
model is checked in 41 ms at most and its best practices read in 0.23 s. Five everyday queries over 300,000 rows
(measures of one to eight levels under `SUMX`, `FILTER` and `TOPN`) take the time they took, within the noise of
the runs.

## Saving and refreshing with little memory (2026-12-28)

[G438](../gaps-open.md#g438-a-save-and-a-refresh-hold-the-whole-datamodel-2026-12-23). The encoded files and the new part wait in a temporary file past a
bound, and no column is held in two forms. Release builds of `lead-merge-1225c`, before and after, by turns on the same machine (Linux, 4 cores, 16 GB, SSD), on models drawn
by our own generator. *Save*: the rows imported from Parquet, then `file.save_as`. *Refresh*: the file opened again, then `model.refresh` of every table. The peak is the most the process held, the rows of the import with it.

| Model | Save, before | after | Refresh, before | after |
|---|---:|---:|---:|---:|
| `events`, 10 M rows (texts), file of 390 MB | 5.0 s, 1.72 GB | 5.1 s, 1.50 GB | 4.9 s, 1.86 GB | 4.8 s, 1.47 GB |
| `sensors`, 10 M rows (numbers), 174 MB | 2.0 s, 0.78 GB | 1.9 s, 0.74 GB | 1.8 s, 0.83 GB | 1.8 s, 0.66 GB |
| `ledger`, 10 M rows, 167 MB (median of 4) | 2.1 s, 0.94 GB | 2.2 s, 0.92 GB | 2.4 s, 1.05 GB | 2.4 s, 0.98 GB |
| `captures`, 10 M rows (long texts), 677 MB (median of 4) | 14.6 s, 2.95 GB | 14.6 s, 2.58 GB | 13.5 s, 3.57 GB | 13.8 s, 2.51 GB |
| `members`, 10 M rows and 10 M members, 346 MB (median of 4) | 14.8 s, 4.44 GB | 15.6 s, 3.92 GB | 14.3 s, 4.43 GB | 13.9 s, 3.92 GB |
| `events`, 60 M rows, 2.2 GB (save: median of 3) | 31.8 s, 6.72 GB | 32.2 s, 4.81 GB | 32.5 s, 6.37 GB | 33.9 s, 3.89 GB |
| `events`, 100 M rows, 3.6 GB | refused | 48 s, 8.22 GB | – | 52 s, 6.35 GB |

- **Time.** The same, within what one run differs from the next (up to 15 % on `members`). A save of a file that only gets a measure more, all its data copied, takes 4.1 s instead of 3.1 at 60 M rows, and 2.7 GB at most instead of 3.3: the part is read back from the disk.
- **What is left at the most.** At 100 M rows, 5.8 of the 8.2 GB are the rows the import holds until each table is written. For `members`, the keys of the relationship
  ([G974](gaps-done.md#g974-a-relationship-between-many-keys-takes-the-most-memory-of-a-save-2026-12-28-closed-2026-12-28)).
- **One core** (`cargo xtask small-machine`, no limit on the memory, one run; the times of the loads are medians of six to nine). A refresh of sixty tables of 100,000 rows takes 486 MB at most instead of 786, one of a star of 30 M rows 633 instead of 902.
  Small models gain nothing: one of texts, 47 MB, takes some 20 MB more to load (366 for 347), and the sixty tables load in 2 to 5 % more time.
- **The bytes** are the same, for the save and the refresh of `events` at 10 M rows, with the clock stopped so that both say one date.

## The keys of a relationship and a project's refresh (2026-12-28)

[G974](gaps-done.md#g974-a-relationship-between-many-keys-takes-the-most-memory-of-a-save-2026-12-28-closed-2026-12-28), [G438](../gaps-open.md#g438-a-save-and-a-refresh-hold-the-whole-datamodel-2026-12-23) and G916. Release builds of
`lead-merge-1225c`, before and after, by turns on the same machine (Linux, 4 cores, 16 GB), on models drawn by our own generator (seed 178781). *Save* and *refresh* as above; *ask*: the project opened again and one question that counts the
different values of each column of its facts. The peak is the most the process held. Medians.

| Model | Runs | Save, before | after | Refresh, before | after |
|---|---:|---:|---:|---:|---:|
| `members`, 10 M members, 2.5 M facts, `.pbix` of 360 MB | 6, 7 | 9.1 s, 1.87 GB | 8.4 s, 1.22 GB | 9.1 s, 1.72 GB | 8.4 s, 1.00 GB |
| `events`, 10 M rows, a key of texts, `.pbix` of 394 MB | 3 | 5.4 s, 1.93 GB | 4.5 s, 1.82 GB | 5.7 s, 1.52 GB | 5.2 s, 1.39 GB |
| `events`, 60 M rows, `.pbix` of 1.88 GB | 2 | 29.6 s, 5.37 GB | 28.1 s, 4.98 GB | 34.5 s, 4.46 GB | 33.6 s, 4.10 GB |
| `members`, project | 1 | – | – | 68.8 s, 7.66 GB | 35.5 s, 0.79 GB |
| `events`, 10 M rows, project | 1 | – | – | refused | 34.9 s, 0.83 GB |
| `events`, 60 M rows, project | 1 | – | – | refused | 193.8 s, 3.67 GB |

- **Asked after its refresh**, the project `members` answers in 3.6 s and 0.83 GB at most, for 4.9 s and 3.12 GB. The project of 60 M rows answers in 34 s, most of it to decompress its data file.
- **Refused before**: the texts of `events` past the size a Parquet file read whole may have, and any table past 50 M rows.
- **Stopped.** The refresh of the project `members` at 1 M rows, killed at seven moments, left the old data file whole each time and no other file; so did a disk of 20 MB, too small for the new file. With 5 and 12 MB for temporary files it goes through.
- **The bytes** are the same with the clock stopped, on both models at 1 M rows: a `.pbix` saved, refreshed, and made from a project's rows. The rows of a project's data file are the same too.

## The DAX engine bench

`cargo xtask engine-bench` runs 22 DAX queries, shaped like report visuals, through BIcraft's
evaluator (`dax.evaluate` over `bicraft-cli mcp`) on a star schema from 10 k to 100 M fact rows. It
records BIcraft's times and peak memory, and checks every answer cell by cell against reference
results. The storage engine it exercises is described in [storage engine](storage-engine.md),
and the memory budget and limit in [beyond RAM](beyond-ram.md).

### Model and queries

- **Model** (`xtask/src/engine_bench.rs`): a star schema, all Import. `Ventes` (the fact, N rows:
  `Date`, `ProduitKey`, `MagasinKey`, `ClientKey`, `Quantite` int64, `Montant` currency),
  `Produit` (1,000 rows: 10 categories, 50 subcategories, catalogue price), `Magasin` (200 rows,
  8 regions), `Calendrier` (2021-01-01 to 2025-12-31, marked as date table). Three active
  many-to-one single-direction relationships from the fact. `ClientKey` has N / 10 distinct
  values (high cardinality: 10 M customers at 100 M rows). Eight measures: `CA` (SUM), `Qte`,
  `Nb clients` (DISTINCTCOUNT), `CA YTD` (TOTALYTD), `CA N-1` (SAMEPERIODLASTYEAR),
  `CA Var N-1`, `Part CA` (DIVIDE over ALL), `Rang produit` (RANKX). Data: a deterministic
  generator (splitmix), uniform keys, amount = quantity × price × (1 − discount 0–30 %).
- **Queries** (`xtask/engine-bench/queries.json`, Q01 to Q22): totals, `SUMMARIZECOLUMNS` by
  category / month / store × category, `DISTINCTCOUNT` (total, by region), `CALCULATE` with a
  dimension filter, `TREATAS` filter tables as Desktop's slicers write them, YTD, last year,
  share of total with `ALL`, `RANKX` over products, `TOPN`, `FILTER` over the fact, row-by-row
  `SUMX` with `RELATED`, Desktop's `TOPN 501` table by customer, a `COUNTROWS` of a grouping by
  customer, `ROLLUPADDISSUBTOTAL`, `AVERAGEX`, a `KEEPFILTERS` filter on a fact column,
  `MIN`/`MAX`. Each has a full `ORDER BY` or one row.
- **Variants** (`engine-bench gen --variant bigdim|skew`, `xtask/src/engine_variants.rs`), 14
  queries each:
  - `bigdim` (`queries-bigdim.json`): the standard data plus a `Client` dimension of one customer
    per five sales lines (2 M customers at 10 M sales) with a unique name, a segment (6), a city
    (2,000) and its country (40), an age band (7) and a loyalty flag, related to
    `Ventes[ClientKey]`. Queries filter or group by the dimension: `TREATAS` slicers on
    attributes, `CALCULATE` with an attribute filter, a range on the key (`CALCULATE` and
    Desktop's between slicer `FILTER(KEEPFILTERS(VALUES(…)), AND(…))`), groupings by attributes,
    a `TOPN 501` table by customer name, `AVERAGEX` over the customers, customers over a
    threshold, `SUMX` with `RELATED` to the dimension, a slicer on three names, a city's detail
    table.
  - `skew` (`queries-skew.json`): Zipf-like keys with integer weights (100,000 products and the
    200 stores with weight `1/k`, customers `1/(k + 100)`), sales in date order with mostly one
    unit and no discount, an order number shared by 1–5 lines (`Ventes[NumCommande]`, 3.3 M
    distinct texts at 10 M), 1 % anonymous sales (blank customer) and the customer dimension.
    Queries: groupings over skewed keys, `TOPN 501` tables by product, order number and
    customer, distinct counts of the order numbers, the biggest and a tiny product, `RANKX` over
    the 100,000 products, a `FILTER` on rare quantities, the blank row.

### Data and reference results

`oracles/engine-bench/run.ps1` builds one tier end to end in `<data-dir>\r<N>` (Windows only):

| Step | What it does |
|---|---|
| `seed` | `engine-bench gen` writes CSV files of 10,000 sales lines and `build.json`; `bicraft-cli run` builds `seed.pbix` from them (M partitions `Csv.Document(File.Contents(...))`); then the CSV files of N lines replace them at the same paths. |
| `refresh` | Power BI Desktop opens `seed.pbix`, refreshes the model by TOM over the N-line files and saves the database with AMO `ImageSave`; `engine-bench swap-datamodel` puts that image in the package as its `DataModel` → `bench.pbix`. The VertiPaq data is then encoded, compressed and segmented by the real engine. |
| `own` | Instead of `seed` + `refresh`, without Desktop: CSV files of N lines, and `bicraft-cli run` builds `bench.pbix` with the data encoded by BIcraft itself. |
| `desktop` | `desktop.ps1` runs each query once in Desktop on `bench.pbix` and records its answers, untimed: the reference results. |
| `bicraft` | `engine-bench bicraft` runs the queries through `bicraft-cli mcp` → `bicraft.json`. |
| `compare` | Checks BIcraft's answers against the reference → `answers.md`, `answers.json`, with BIcraft's own times of the queries that agree. |

A tier's files stay in `<data-dir>`; nothing is committed. The comparison requires the same
result sets, row counts and rows in order, numbers within 1e-9 relative, and matches columns by
name (an order difference is reported). A query whose answer differs is reported as such and its
times are not counted. The bench times BIcraft only.

### Regimes and harness

- **Start**: a fresh process per query: process start, MCP `initialize`, `file.open`, then the
  query once (it decodes the columns it needs).
- **Cold**: one session with the data open, `dax.clear_cache` before each run (it empties the
  storage engine's caches and kept results, and keeps the data, its dictionaries and, since 2026-12-28, the
  facts of whole columns unless `BICRAFT_FACTS=0`), median of 3.
- **Warm**: one session runs every query once, then 5 more times (median; a query over 10 s is
  repeated once). Warm answers come from the storage engine's caches.
- Also recorded: `file.open`, the first `COUNTROWS(Ventes)` (XPress9 decompression + ABF parse +
  metadata index), per fact column the first and second `MAX` (decode + scan against scan), the
  server-side `elapsed_ms`, and the process' peak working set.
- **The timed client is a release build.** `cargo xtask engine-bench bicraft|rounds` from a debug
  xtask re-runs itself through `cargo run --release`: a debug client parsing a 2,000-row answer
  (Q05) took longer than the query. The wall time includes sending, answering and parsing every
  row.
- **Interleaved rounds.** `engine-bench rounds --rounds 3 --modes without,with` measures round 1
  (without, then with report-derived aggregations), then round 2, and so on, so a load change
  weighs on both modes alike. Each round stays in `bicraft[-aggs].roundN.json`; they are merged
  into `bicraft.json` / `bicraft-aggs.json`: per query, the median of each timing over the rounds,
  every round's times under `rounds`, the highest peak memory. A query whose results differ
  between two rounds no longer counts as the same.
- **`engine-bench check --data <data-dir>`** reads every size folder and fails when a query's
  results differ from the reference. It is run at each milestone.

### Running it

```powershell
# outside a synced folder; the Desktop steps take a lock so that one Desktop runs at a time
$env:CARGO_TARGET_DIR = '<target-dir>'
cargo build --release -p bicraft-cli -p xtask
# one tier end to end: seed, refresh in Desktop + ImageSave, reference results, BIcraft, compare
powershell -ExecutionPolicy Bypass -File oracles\engine-bench\run.ps1 -Rows 1000000 -Data <data-dir> -Target <target-dir>
#   -Steps desktop,bicraft,compare reuses the tier's bench.pbix; -Only Q01,Q05 runs a subset
#   -Variant bigdim|skew: the variants (r<N>-<variant>)
#   -Steps own,bicraft: data encoded by BIcraft, no Desktop
<target-dir>\release\xtask.exe engine-bench rounds --bin <target-dir>\release\bicraft-cli.exe --pbix <data-dir>\r1m\bench.pbix --dir <data-dir>\r1m
<target-dir>\release\xtask.exe engine-bench check --data <data-dir>
```

`cargo xtask engine-bench` with no step prints every step and its options. The variants build
their data with BIcraft only:

```powershell
powershell -ExecutionPolicy Bypass -File oracles\engine-bench\run.ps1 -Rows 10000000 -Variant bigdim -Steps own,bicraft -Data <data-dir> -Target <target-dir>
```

The fact of a variant is written in one file and one partition per 4 M lines (BIcraft's M read
files of at most 256 MB before the fast CSV path; the split is kept so the data stays the same).

**Machine.** AMD Ryzen AI 9 365 (10 cores, 20 threads), 31 GB RAM (free memory between 2.6 and
15.6 GB: other workloads held up to 12.7 GB), Windows 11 10.0.26200, Defender on, data on NTFS
outside any synced folder, rustc 1.99.0, release builds. Milestones run on a quiet machine (no
build running, CPU ≤ 12 % at the start); other sections say when the machine was shared.

### Milestone 2 (2026-10-25)

`main` 2bc2aed: storage engine, worker pool, grouped-sum kernel, result path without copies,
faster open of a large PBIX. Release client, 3 interleaved rounds (without, then with
aggregations), quiet machine, **on battery** (BIcraft's absolute times are slightly pessimistic,
see the bisect below). The 100 M `bench.pbix` was regenerated once, measured, then deleted. All 22
results were identical to the reference in every round, tier and mode.

Median over the 22 queries of each query's median:

| Rows | Mode | `file.open` | Start | Cold | Warm | Peak memory |
|---|---|---:|---:|---:|---:|---:|
| 1 M | without | 28 ms | 64 ms | 1.7 ms | 0.4 ms | |
| 1 M | with | | 60 ms | 0.6 ms | 0.4 ms | |
| 10 M | without | 68 ms | 120 ms | 3.9 ms | 0.4 ms | |
| 10 M | with | | 117 ms | 0.6 ms | 0.5 ms | |
| 100 M | without | 0.44 s | 0.61 s | 23.8 ms | 0.4 ms | 5.40 GB |
| 100 M | with | | 0.59 s | 1.8 ms | 0.5 ms | 6.90 GB |

The two heaviest queries, Q17 (table by customer, `TOPN 501` over one group per customer) and
Q05 (store × category, 2,000 rows), in ms:

| Rows | Query | Cold without | Cold with | Warm without | Warm with |
|---|---|---:|---:|---:|---:|
| 1 M | Q17 | 22.3 | 11.2 | 10.9 | 9.6 |
| 1 M | Q05 | 8.1 | 4.9 | 5.9 | 5.2 |
| 10 M | Q17 | 174 | 102 | 96 | 91 |
| 10 M | Q05 | 11.3 | 5.3 | 5.7 | 4.9 |
| 100 M | Q17 | 3,322 | 1,003 | 980 | 880 |
| 100 M | Q05 | 39.2 | 7.9 | 5.6 | 5.9 |

- **Start at 100 M** (process + `initialize` + `file.open` + the query) is 0.49–0.85 s per query,
  except Q17 (3.7 s), Q07 and Q18 (1.2 s each). At the first milestone (`main` 4505911, on AC) it
  was 1.96 s median, with `file.open` at 1.13 s.
- **Peak memory at 100 M** (working set, highest of the 3 rounds): 5.40 GB without aggregations,
  6.90 GB with them (first milestone: 5.48 / 7.01 GB).
- **Most warm answers take 0.3–0.5 ms.**
- **Bisect.** Some cold times looked slower than at the first milestone (Q09–Q11, Q16, Q17,
  Q19–Q21: 0.3–1.5 ms at 10 M, 3–9 ms at 100 M, Q17 3,080 → 3,322 ms). Four binaries (4e7ee73,
  the kernel merge 629c7a0, the results branch 2c3b5ff, 2bc2aed) ran 3 interleaved rounds each at
  10 M. Only one regression came from code: Q16 ~15 % slower since the kernel merge (cold 3.7 →
  4.1–4.5 ms; fixed below). Q05 (28 → 16 ms, the results branch) and Q03 (5.5 → 4.6 ms, the
  kernel) got faster. The rest of the difference came from running on battery.
- The first launch of a freshly built executable is slow once (the operating system scans a new
  binary: 0.68 s for Q01 in round 1, 0.06 s in rounds 2 and 3).

**Q16 fix, on AC** (`feat/q16`, `docs/dev/storage-engine.md` "Columns in one run"). The kernel merge
copied and walked the 1,034 row counts of each block for a column in one RLE run, and counted
rows in a separate pass. The deltas are now taken only when they cost fewer steps than adding
per row, and a lone run column adds and counts in one loop. `kernel_micro` at 10 M rows: Q16-like
15.1 → 12.1 ms on 1 thread, 1.71 → 1.53 ms on 20 threads; Q03 and Q04 unchanged. Cold on the
real files after the fix, without aggregations (milestone 2 in brackets), ms:

| Query | 1 M | 10 M |
|---|---:|---:|
| Q16 | 1.0 (1.3) | 2.4 (3.5) |
| Q03 | 1.1 (1.7) | 3.3 (3.7) |
| Q04 | 1.4 (1.7) | 3.4 (4.1) |
| Q05 | 7.0 (8.1) | 9.8 (11.3) |
| Q17 | 26.1 (22.3) | 157 (174) |

With aggregations, Q16 answers in 0.5 ms cold at both tiers; warm, Q16 takes 0.4 ms and Q17
9.5 / 84.5 ms. Apart from Q16, the gain comes from running on AC. At 1 M, Q17 cold is noisy
(rounds of 20–31 ms).

### Scaling from 10 k to 100 M rows (2026-10-24)

The first measurement with the storage engine (`dff9d4d`), one session per tier, data encoded by
the engine:

| Fact rows | Answered / refused | `file.open` | Peak memory | Refused before the storage engine |
|---:|---|---:|---:|---:|
| 10 k | 22 / 0 | 13.3 ms | 0.02 GB | 1 |
| 100 k | 22 / 0 | 26.8 ms | 0.03 GB | 1 |
| 1 M | 22 / 0 | 52.2 ms | 0.09 GB | 3 |
| 10 M | 22 / 0 | 228 ms | 0.66 GB | 5 |
| 50 M | 22 / 0 | 939 ms | 3.33 GB | 8 |
| 100 M | 22 / 0 | 1.81 s | 6.61 GB | 22 |

- **Start**: 6–29 ms per query at 10 k rows, 0.7–1.7 s at 100 M (5.3 s for Q18 and 7.3 s for
  Q17, one row per customer).
- **Warm**: the storage engine's caches (grouped scans, lookup tables, kept `SUMMARIZECOLUMNS`
  tables and iterator results, distinct values) answer most repeated queries in under 1 ms.
- **Memory**: the fact columns stay in their VertiPaq segments (bit-packed and RLE); most of the
  peak at 100 M is the formula engine's one row per customer (Q17, Q18).
- **Slowest cold scans at 100 M** were those through the per-row path: Q02 43 ms (a
  hash-encoded column read through a table per code), Q15 37 ms (a filtered scan), Q04 77 ms and
  Q19 124 ms (60 and 48 groups through a lookup table). The kernels and the worker pool below
  addressed them.
- **Limits**: 2 × 10^11 row visits per query, 50 M grouping combinations, 2 × 10^9 rows per table,
  an 8 GiB decompressed backup. Before the storage engine they were 2 × 10^10 row visits, 2 M
  groupings, 50 M rows per table and 1 GiB, and every query was refused at 100 M.

### With and without report-derived aggregations (2026-10-24)

Aggregations derived from a bench report with one page per query (`docs/dev/storage-engine.md`,
"Aggregations"; `cargo xtask engine-bench report` lists its commands, `gen` writes them into
`build.json`, and `engine-bench bicraft --aggregations` applies them in memory to an older
`bench.pbix`). "Without" applies the same report with the aggregations off (`--report`); "with"
builds them in the foreground after the data load (`dax.aggregations {"build": true}`, timed
apart) and keeps them through `dax.clear_cache`, like a precomputed aggregation table. In a
session that does not ask for them, a background job builds them while the session is idle, so
no query waits for them. 22/22 identical at every size, in both modes.

| Rows | Aggregations | Rows (% of the fact) | Memory | Build | Peak memory without / with | Scans answered |
|---|---|---|---|---|---|---|
| 1 M | 8 | 165,226 (16.5 %) | 15.6 MB | 0.4 s | 0.09 / 0.12 GB | 86 of 94 |
| 10 M | 8 | 1,527,986 (15.3 %) | 139 MB | 2.2 s | 0.60 / 0.77 GB | 86 of 94 |
| 50 M | 8 | 9,098,772 (18.2 %) | 847 MB | 18.7 s | 2.82 / 3.91 GB | 86 of 94 |
| 100 M | 8 | 14,098,532 (14.1 %) | 1.31 GB | 42.6 s | 5.55 / 7.37 GB | 86 of 94 |

- The aggregations: year × category × region, product, day, category × store, product ×
  quantity, year × category × store, year × product × region, customer (at 1 M). The eight scans
  left to the fact are distinct counts of customers under a filter or grouping on another table
  (Q07, Q18), whose grain would be close to the size of the fact.
- The cold median is about 2 times as fast with them at 1 M, 4 times at 10 M and 9 times at 50 M
  and 100 M. Start and warm do not change (warm is answered by the scan cache either way).
- `cargo xtask engine-bench aggs-summary --data <data-dir>` prints the table for the size folders
  that have `bicraft-aggs.json`.

### Distinct counts, compact and kept aggregations (2026-12-01)

Measured at 10 M rows, the release build of `perf/g31-g32` against its base (`c2021e45`), three
alternating rounds each (`engine-bench rounds --rounds 1`, medians of the three), on the machine
above while other builds ran on it (so a few milliseconds are noise). 22/22 answers identical
between the two builds and the two modes in every round.

| 10 M rows, with aggregations | Base | Now |
|---|---|---|
| Aggregations | 8 | 10 (2 with distinct-count bitmaps) |
| Rows | 1,527,986 | 1,527,399 |
| Memory | 139.3 MB | 69.6 MB |
| Scans answered | 90 of 98 | 98 of 98 |
| Build, round 1 / 2 / 3 | 5.06 / 3.25 / 2.78 s | 2.50 s built / 1.18 / 1.50 s read back from disk |
| Peak working set (median) | 0.67 GB | 0.55 GB |
| Cold median of the 22 queries | 3.18 ms | 2.58 ms |
| Q07 cold (distinct customers by region) | 41.0 ms | 3.0 ms |
| Q18 cold (active customers in 2024) | 16.5 ms | 2.6 ms |

- Without aggregations nothing changed (cold median 6.00 against 5.79 ms, warm 0.74 against
  0.72 ms: noise).
- Rounds 2 and 3 of "now" found the file the first session kept (77.7 MB for the fact) and read
  it back instead of building; the base builds every session (its round-to-round spread is the
  machine's load).
- The two new aggregations hold one bitmap of customer codes per year (5 rows, 0.6 MB) and per
  region (8 rows, 1.0 MB).
- Not measured at 100 M in this round: the 100 M tier, buildable again since G50 lifted the 16,777,216-row cap (2026-12-01), was measured with aggregations on 2026-12-23
  ([below](#aggregations-at-100-m-rows-under-the-byte-budget-2026-12-23)).

### Spread measures from aggregations (2026-12-02)

Measured at 10 M rows (the engine bench's `bench.pbix`), the release build of `perf/g32-more-aggs`,
one session per mode, two alternating rounds (without, with, without, with), on the machine above
while other agents' builds ran on it. The session adds three model measures, `MEDIAN`,
`STDEV.S` and `VAR.P` of `Ventes[Quantite]`, and one visual showing them by region, category and
year (not the bench report: the 22 bench queries have no such measure and are unchanged).
Before this change these measures were always computed from the fact, as without aggregations.
Cold = `dax.clear_cache` before each run, the engine's own `elapsed_ms` (whole milliseconds),
three runs per round. Answers identical in all four sessions.

| 10 M rows, cold | Without aggregations | With |
|---|---|---|
| By region: median, standard deviation, variance | 14–18 ms | under 1 ms |
| By category × year: median, variance | 9–22 ms | under 1 ms |
| Two categories (`TREATAS`): median, standard deviation | 6–11 ms | under 1 ms |
| Aggregations built for the visual | — | 2 (40 and 400 rows), 80 KB, 0.19–0.24 s |

The 400-row aggregation keeps the rows per code of `Quantite` (a handful of values per row). No
real-number column exists in the bench's model, so real-number sums were measured only by the
tests on synthetic data (`crates/engine/src/preview_eval_aggs_tests.rs`).

### Aggregations at 100 M rows under the byte budget (2026-12-23)

The plan keeps to a byte budget since 2026-12-01 (1 GiB, or a quarter of the session's memory budget), and the
aggregations had not been measured at 100 M rows since. `engine-bench gen --rows 100000000`, the PBIX built by
`bicraft-cli run` (36 s, peak 6.3 GiB, 1.05 GiB on disk), then `engine-bench rounds --rounds 3 --modes without,with
--warm 5 --fresh 1`: Linux, 4 cores, 16 GB, release build without link-time optimization, nothing else running.

| 100 M rows, median of three rounds | Without | With |
|---|---:|---:|
| Aggregations | | 11 (3 of them bitmaps of the customers met) |
| Rows (% of the fact), memory | | 4,099,418 (4.1 %), 269 MiB |
| Plan and build, first session | | 20.3 s, 11.5 of them the plan |
| Read back from disk, later sessions | | 14.6 and 14.3 s, nearly all of it the plan |
| Cold median of the 22 queries | 146 ms | 0.9 ms |
| Q04, Q05, Q07, Q18 cold | 244, 152, 1,263, 305 ms | 0.9, 6.0, 4.6, 6.7 ms |
| Q17 cold (one group per customer, on the fact) | 1,243 ms | 1,383 ms |
| Warm median | 0.33 ms | 0.29 ms |
| New process to first answer, median | 1.34 s | 1.35 s |
| Peak working set, largest of the three | 2.21 GiB | 2.51 GiB |

- **The answers** are the same in both modes and in every round, for the 22 queries. None is compared with
  reference results at this size.
- **The byte budget** drops nothing: 269 MiB of 1 GiB. Under a memory limit of 2 GiB it is 256 MiB, but the
  background job is refused before it plans (it holds the six columns of the fact, 1.1 GiB): every query reads the
  fact, and the process stays at 1.6 GiB while the job tries.
- **Without aggregations**, all 22 queries, twice each, stay within a container of 2,300 MiB under
  `BICRAFT_MEMORY_LIMIT=2G` (peak 1,830 MiB, nothing refused).

### MCP replies in compact form (2026-12-01)

A tool result's text content is now the compact JSON of its `structuredContent`, serialized once
(`docs/dev/mcp.md`, "Errors"), instead of an indented copy. Measured at 10 M rows, the release build
of `perf/g31-g32` with and without the change (both with the G32 aggregations), three alternating
rounds; 22/22 identical in both modes.

| 10 M rows, ms (median of 3 rounds) | Before | After |
|---|---|---|
| Q05 reply (2,000 rows) | 428 KiB | 313 KiB |
| Q05 warm, without / with aggregations | 7.9 / 7.2 | 6.5 / 5.6 |
| Q13 warm, without / with aggregations | 3.1 / 3.3 | 2.4 / 2.6 |
| Q05 cold, without / with aggregations | 13.4 / 8.9 | 12.7 / 7.3 |
| Cold median of the 22 queries, without / with | 4.42 / 1.83 | 4.28 / 1.72 |
| Q17 warm (grouped scan of 1 M customers, 501 rows returned) | 33.9 | 34.3 |

- Q05's evaluation takes about 2 ms of its 6.5 ms warm; the rest is building, sending and
  reading back its rows. A probe reading the reply line only (no parse) measured 3.7–5.5 ms
  against 5.0–7.1 ms before.
- Queries returning few rows do not change (the median moved within the noise).

### One group per customer (2026-12-10)

Measured at 10 M rows (the engine bench's `bench.pbix`), the release build of `perf/g31-q17`
against its base (`228ac267`), three alternating rounds (base, change, base, change, …;
`engine-bench rounds --rounds 1 --modes without`), on the machine above. Another agent's builds
ran between the rounds: each round started only once the processor's load was at most 20 %
(it was 0–8 % at each start). 22 of 22 queries returned the reference answers in every round, and
`engine-bench check` found 22 of 22 the same for both builds. Indicative; the 100 M tier was not
run.

| 10 M rows, without aggregations, ms (median of 3 rounds) | Base | Now |
|---|---|---|
| Q17 cold (`TOPN 501` over 1 M customers) | 87.3 (79.9–104.8) | 69.9 (66.5–71.9) |
| Q17 warm | 26.9 (25.4–33.8) | 9.4 (9.4–11.5) |
| Q17 first run in a fresh session | 93.9 | 68.1 |
| Cold median of the 22 queries | 3.10 | 3.00 |
| Warm median of the 22 queries | 0.24 | 0.21 |
| Start median (launch, open, first query) | 119.6 | 136.1 |
| Q05 warm, reply of 2,000 rows (wall / engine `elapsed_ms`) | 5.15 / 1 | 4.68 / 1 |
| Peak working set | 0.48 GB | 0.48 GB |

- Q17 warm is about 2.9 times as fast: the top-k reads each customer's sum from the kept scan
  instead of building a million values ([storage-engine.md](storage-engine.md#one-group-per-customer-2026-12-10-g31)).
  Cold, the grouped scan of the value-encoded `Montant` by a million customers sums data ids
  instead of looking each row's value up through two tables.
- The start median moved from 118–123 ms to 121–138 ms over the rounds while the first queries'
  own times stayed within a few milliseconds either way (Q16 and Q20 started sooner, Q08 later):
  process launch and `file.open` vary from one launch to the next, and no code they run changed.
- Replies: Q05's 2,000 rows cost about 3–4 ms between the engine's answer and the client's parsed
  reply (2 ms per 1,000 rows, building the rows included in the engine's 1 ms), down from 4 ms
  per 1,000 before the compact replies; the rows stay objects keyed by column name.

### Grouped sums in one word, rows as text (2026-12-23)

G31 ([storage engine](storage-engine.md#grouped-sums-one-word-per-group-sumsrs-2026-12-23-g31)): a virtual
machine of 4 threads (Intel Xeon, 2.8 GHz, 16 GB, Linux) with nothing else running. The files are the
engine bench's (`engine-bench gen`, then `bicraft-cli run`), aggregations off. One session of the release
build before and one of the build after are open together and asked in turn: `dax.clear_cache`, a cold
run, a warm run, timed from the request's line to the reply's. Every reply is the same bytes, 22 of 22 at
both sizes. At 10 M rows, medians of five rounds of 45 runs each (a ratio is the median of the five
rounds' own); at 100 M, of 11 runs. In ms:

| Query | Cold, 10 M | Warm, 10 M | Cold, 100 M |
|---|---:|---:|---:|
| Q03, one sum by category | 10.6 → 6.8 (×1.5) | 0.31 → 0.29 | 58 → 37 (×1.6) |
| Q04, two sums by month | 18.4 → 12.1 (×1.55) | 0.42 → 0.39 | 145 → 116 (×1.25) |
| Q05, 2,000 cells | 21.9 → 15.4 (×1.4) | 3.54 → 2.36 (×1.5) | 145 → 108 (×1.3) |
| Q17, `TOPN 501` by customer | 107 → 44 (×2.2) | 21.9 → 15.6 (×1.4) | 1,399 → 650 (×2.2) |
| Q13, 1,000 products and their rank | 11.9 → 7.9 (×1.5) | 1.60 → 1.12 (×1.5) | 62 → 50 (×1.2) |
| Q02, Q08, Q10–Q12, Q14, Q16, Q19, Q20 | ×1.4–1.6 | level | ×1.3–1.9 |
| Q21 | 18.3 → 16.1 (×1.2) | level | 150 → 126 (×1.2) |
| Q01, Q06, Q07, Q09, Q15, Q18, Q22 | ×0.96–1.07 | level | ×0.94–1.2 |
| All 22, geometric mean | ×1.32 | ×1.07 | ×1.34 |

- **Q17's gain varies**, from ×1.7 to ×2.5 over the five rounds: at this size the scan waits for memory,
  which a virtual machine shares. With a second sum by customer it goes from 119 to 51 ms (15 runs).
- **Q05 and Q13 warm** are mostly their rows (2,000 and 1,000), now written as text at once: 2,000 rows
  took 1.09 ms to build as objects, write, escape and drop, and take 0.25 ms. A
  reply of 219,000 rows (75 MB: a date, a store, two sums) goes from 725 to 404 ms warm, and the peak of
  its session from 0.71 to 0.35 GB (11 runs).
- **Peak memory** of the session after the 22 queries: 0.41 → 0.31 GB at 10 M rows, 2.52 → 2.00 GB at 100 M.
  Of a new process that answers Q17 alone: 270 → 218 MB at 10 M.
- **Not faster**: distinct counts by group (Q07, Q18), whose rows still look their code up. Q07 is the
  slowest cold query at 100 M now, 1.8 s.
- The kernels alone, by shape and thread count, are in the storage engine's note.

### The engine lots on one tree (2026-12-24)

The gain above was measured on the lot's own branch. The same bench on the merged tree of 2026-12-24, without and
with the three lots of `claude/merge-engine-lots` (grouped sums, 131 DAX functions, long chains): a cloud
machine of 4 threads (Linux, 16 GB), release builds, 10 M rows, aggregations off, `engine-bench bicraft` five times
for each build in turns, medians of the five rounds, in ms. The same answers, 22 of 22.

| Query | Cold | Warm |
|---|---:|---:|
| Q03, one sum by category | 7.76 → 4.98 (×1.56) | 0.12 → 0.11 (×1.10) |
| Q04, two sums by month | 13.2 → 7.24 (×1.82) | 0.15 → 0.12 (×1.22) |
| Q05, 2,000 cells | 13.4 → 10.1 (×1.33) | 3.40 → 2.12 (×1.60) |
| Q13, 1,000 products and their rank | 8.93 → 5.83 (×1.53) | 1.42 → 0.97 (×1.47) |
| Q17, `TOPN 501` by customer | 98.5 → 35.7 (×2.76) | 12.8 → 8.75 (×1.47) |
| All 22, geometric mean | ×1.39 | ×1.20 |

- **Peak memory** of the session: 0.44 → 0.32 GB (the highest of the rounds).
- **Models nobody tuned for** ([below](#data-nobody-tuned-for-2026-12-23)): the fourteen drawn by seed 20261224 at
  300,000 rows, 336 queries. The same answers with both builds, and no gain: scans that small take a few
  milliseconds. Cold ×0.99 on average in one pass of each build, ×1.04 over the four models that seemed slower
  (`staff`, `meters`, `tasks`, `members`), three passes in turns.

### Four speed lots on one tree (2026-12-24)

G31, G32, G233, G234 and G239: the tree of 2026-12-24 (`lead-merge-1224b`) before and after `claude/fast-path-edges`,
`claude/query-race`, `claude/g239-measure-conditions` and `claude/beyond-ram`, merged by
`claude/merge-speed-lots`. A cloud machine of 4 threads (Linux, 16 GB) with nothing else of ours running,
release builds, both builds in turns, `dax.clear_cache` before each cold run, medians of five unless said.

**The sales star, 10 M rows**, `engine-bench bicraft`, aggregations off: the same 22 answers in every round.
Cold is the 22 queries fifteen times each in one session, the columns already read.

| Query | Cold, ms | Warm, ms |
|---|---:|---:|
| Q07, distinct customers by region | 25.4 → 10.5 (×2.4) | 0.51 → 0.42 |
| Q09, two filters, sums by region | 15.4 → 13.5 (×1.1) | 0.64 → 0.64 |
| Q18, customers of 2024 | 20.9 → 8.2 (×2.5) | 0.43 → 0.34 |
| Q17, `TOPN 501` by customer | 38.2 → 40.0 | 9.0 → 9.3 |
| Q19, by region and year with subtotals | 9.1 → 10.3 | 0.53 → 0.54 |
| All 22, geometric mean | ×1.09 | ×1.01 |

The others are level (×0.95 to ×1.14 for those over a millisecond). Peak of the session: 294 → 285 MB, medians
of `engine-bench bicraft` run five times for each build.

**Fourteen models nobody tuned for** ([below](#data-nobody-tuned-for-2026-12-23)), 1 M rows each, seed
20261224, `engine-bench unseen run --threads 4 --reps 5`, cold, 24 queries a model:

| Model | Cold, geometric mean | Its 24 queries, sum | Peak memory |
|---|---:|---:|---:|
| `calls` | ×1.25 | 515 → 259 ms | 151 → 129 MB |
| `claims` | ×1.21 | 362 → 292 ms | 365 → 189 MB |
| `events` | ×1.27 | 1,002 → 582 ms | 333 → 267 MB |
| `ledger` | ×1.02 | 440 → 435 ms | 492 → 468 MB |
| `members` | ×1.53 | 2,210 → 1,413 ms | 708 → 636 MB |
| `meters` | ×1.13 | 582 → 440 ms | 288 → 278 MB |
| `orders` | ×1.58 | 1,969 → 445 ms | 592 → 345 MB |
| `sensors` | ×1.32 | 2,418 → 473 ms | 692 → 365 MB |
| `staff` | ×1.29 | 271 → 177 ms | 89 → 105 MB |
| `stock` | ×1.18 | 492 → 291 ms | 214 → 193 MB |
| `survey` | ×1.07 | 2,820 → 2,508 ms | 2,338 → 2,347 MB |
| `tasks` | ×1.24 | 1,613 → 466 ms | 362 → 221 MB |
| `wide` | ×1.19 | 1,855 → 969 ms | 2,646 → 2,523 MB |
| `zones` | ×1.03 | 435 → 347 ms | 194 → 189 MB |
| All 336 queries | ×1.23 | 17.0 → 9.1 s | |

Warm ×1.09. The questions' likes on the star of the same size, 256 of them: ×1.15. The same answers; nine of the
592, sums of doubles added in another order, differ by their last digits (1.9·10⁻¹⁴ of the value at most). No gain on
`ledger` and `zones`, little on `survey`. `staff` holds more at its peak.

**What each lot made faster**, asked of the star (10 M rows) and of four models of that seed that are unlike it
(1 M rows): `orders` (three facts, 495,000 customers with text keys), `claims` (379,000 policies with text keys, one
in six missing), `calls` (callers known by the facts alone, filters both ways) and `stock` (two facts, a snowflake).
Milliseconds, cold; "refused" is past 5 s or past the combinations allowed.

| What is asked | star | `orders` | `claims` | `calls` | `stock` |
|---|---:|---:|---:|---:|---:|
| **`fast-path-edges`** | | | | | |
| the 502 largest pairs of a key and a product | 29.5 → 29.3 | refused → 135 | 169 → 99.6 | 42.3 → 15.2 | 15.9 → 16.6 |
| the first 502 names with an attribute and a sum | 8.07 → 7.20 | 724 → 715 | 619 → 288 | 64.8 → 18.3 | 138 → 61.6 |
| the 100 largest of `ADDCOLUMNS(SUMMARIZE(…), …)` | 509 → 294 | 2,801 → 208 | 2,045 → 2,431 | 66.2 → 37.6 | 561 → 58.4 |
| how many pairs of a key and a product | 1,667 → 1,628 | 1,763 → 1,862 | 1,085 → 1,046 | 121 → 116 | 302 → 314 |
| the 502 largest keys by `SUMX` of a product | 12.4 → 13.5 | refused → 147 | refused → 436 | refused → 16.8 | 15.9 → 15.9 |
| the first 502 names | 1.30 → 1.34 | 3,639 → 488 | 368 → 164 | 2.43 → 2.03 | 28.9 → 45.5 |
| the 502 largest names, three years side by side | 36.8 → 31.3 | 149 → 234 | 142 → 146 | 17.1 → 31.5 | 12.6 → 13.5 |
| running total by day | 126 → 107 | 52.2 → 38.4 | 88.6 → 67.4 | 36.5 → 32.8 | 80.3 → 76.4 |
| **`query-race`** | | | | | |
| distinct keys by month | 72.8 → 30.9 | 11.1 → 7.16 | 7.24 → 4.64 | 12.2 → 11.3 | 1.56 → 1.38 |
| distinct keys by its attribute | 33.2 → 17.9 | 15.7 → 13.1 | 16.1 → 12.1 | 18.3 → 7.93 | 3.32 → 3.87 |
| distinct keys by a fact column | 33.7 → 16.8 | 2.96 → 2.22 | 12.2 → 5.96 | 5.18 → 3.67 | 1.43 → 1.61 |
| a slicer that searches the dimension's names | 17.5 → 16.0 | 632 → 618 | 219 → 217 | 5.15 → 3.98 | 16.5 → 17.6 |
| `SUMX` of a `FILTER` on a number, by month | refused → 28.9 | 1,355 → 26.3 | 1.96 → 1.87 | 1.51 → 1.39 | 1,784 → 25.0 |
| distinct keys by month, with a condition on a number | 787 → 136 | 16.4 → 8.93 | 25.3 → 17.5 | 48.3 → 21.4 | 6.01 → 5.24 |
| **`g239`** | | | | | |
| rows above the month's average | 1,767 → 121 | 1,490 → 23.0 | 3.47 → 9.16 | 4.24 → 8.76 | 2,288 → 23.2 |
| a key's total in the condition | refused → 390 | refused → 61.8 | refused → 53.8 | refused → 135 | refused → 8.26 |
| a condition on a `VAR` of the row | refused → 462 | refused → 630 | refused → 2.54 | refused → 27.6 | refused → 824 |
| `SUMX` of a `MOD`, by month | refused → 352 | 2.26 → 2.06 | 2.14 → 2.07 | 606 → 37.7 | 329 → 21.0 |
| keys so far by day | refused → 419 | 2,269 → 84.7 | 880 → 73.1 | 917 → 46.8 | 137 → 60.7 |
| keys since January by day | 3,389 → 372 | 751 → 91.9 | 247 → 62.5 | 471 → 55.7 | 52.6 → 46.9 |
| a `CALCULATE` with `KEEPFILTERS` for each key | 65.5 → 19.1 | refused → 114 | refused → 103 | 2,023 → 20.4 | 436 → 7.87 |
| last year's value for each key | 376 → 73.4 | refused → 153 | refused → 156 | refused → 56.0 | 2,366 → 46.3 |
| `SUMMARIZE` by the key with a sum | refused → refused | refused → 660 | refused → 650 | refused → 626 | refused → 59.0 |

Where both answer, the answers are the same; 26 of these 115 cells were refused and are answered. Lost, asked eleven
times again in turns: rows above the average over a million rows (4.0 → 10.8 ms on `claims`, 4.8 → 9.9 on `calls`), three
years side by side on `calls` (18 → 25 ms), and `ADDCOLUMNS(SUMMARIZE(…))` over `claims`, whose facts miss keys (2.2 → 2.5 s).
`SUMMARIZE` by the key over the star is at the limit: 4.1 s in an earlier run, past 5 s in this one.
The other small differences go either way from one run to the next. No gain: how many pairs there are, and a search
among names.

**Under a memory limit**, a page of ten visuals then three clicks (forty queries), medians of three:

| Model | Limit | Time | Peak of the process | Refused, of 40 |
|---|---|---:|---:|---:|
| star | none | 2.0 → 1.1 s | 537 → 425 MiB | 0 → 0 |
| star | 1 GiB | 2.1 → 1.0 s | 479 → 411 MiB | 0 → 0 |
| star | 512 MiB | 2.1 → 1.0 s | 472 → 364 MiB | 0 → 0 |
| star | 192 MiB | 3.2 → 2.4 s | 364 → 330 MiB | 0 → 0 |
| star | 96 MiB | 10.6 → 7.5 s | 260 → 220 MiB | 5 → 5 |
| `orders` | none | 6.7 → 5.2 s | 625 → 615 MiB | 0 → 0 |
| `orders` | 1 GiB | 6.2 → 5.1 s | 574 → 608 MiB | 0 → 0 |
| `orders` | 512 MiB | 6.2 → 8.0 s | 532 → 459 MiB | 0 → 0 |
| `orders` | 256 MiB | 32.1 → 8.5 s | 533 → 361 MiB | 0 → 0 |
| `orders` | 128 MiB | 17.4 → 7.4 s | 429 → 285 MiB | 8 → 4 |
| `claims` | none | 1.7 → 1.8 s | 321 → 289 MiB | 0 → 0 |
| `claims` | 1 GiB | 1.6 → 1.6 s | 311 → 291 MiB | 0 → 0 |
| `claims` | 512 MiB | 1.5 → 1.6 s | 301 → 298 MiB | 0 → 0 |
| `claims` | 192 MiB | 1.6 → 1.8 s | 254 → 257 MiB | 0 → 0 |
| `claims` | 96 MiB | 6.0 → 1.6 s | 260 → 149 MiB | 3 → 3 |
| `calls` | 96 MiB | 0.7 → 0.3 s | 113 → 110 MiB | 0 → 0 |
| `calls` | 64 MiB | 1.4 → 0.7 s | 114 → 99 MiB | 0 → 0 |
| `stock` | 128 MiB | 8.0 → 0.9 s | 275 → 138 MiB | 0 → 10 |
| `stock` | 64 MiB | 10.5 → 1.3 s | 253 → 113 MiB | 7 → 10 |

The same answers wherever both answer. Lost: under 512 MiB, `orders` (495,000 names) takes 8.0 s and not 6.3, in 459 MiB
and not 532: its texts are decoded each time they are read, which a larger budget avoids by keeping them. `stock` has ten queries
refused under 128 MiB that the build before answered with twice the memory allowed
([G439](gaps-done.md#g439-memory-a-limit-does-not-count-2026-12-23-closed-2027-01-01)).

Not measured here: the 100 M tier.

### Aggregations at 100 M rows and on Linux (2026-12-23)

G32, the same machine and files, the build after: `engine-bench rounds --rounds 3 --modes without,with`,
rounds in turn. The 100 M file was built by `bicraft-cli run` in 58 s, with a peak of 8.0 GB, while tests ran.

| | 10 M rows, without → with | 100 M rows, without → with |
|---|---:|---:|
| Same answers | 22 of 22 | 22 of 22 |
| Cold, median of the 22 queries | 8.0 → 1.2 ms | 55.9 → 0.65 ms |
| Warm, median | 0.22 → 0.20 ms | 0.22 → 0.18 ms |
| Peak memory | 0.32 → 0.46 GB | 2.10 → 2.90 GB |
| Aggregations | 10, 1.5 M rows, 70 MB, built in 2.6 s | 11, 4.1 M rows, 282 MB, built in 21.5 s |
| Scans they answer | 90 of 90 | 86 of 90 |

At 100 M, Q17 (one group per customer) stays on the fact: 0.86 s cold without them, 0.79 s with them.
The answers were not compared with reference results (none is kept at 100 M).

### Big dimension and skewed data (2026-10-26)

`feat/bigdim`, 10 M sales, data built by BIcraft (`-Steps own,bicraft`), release client, 3
interleaved rounds before / after, median per query (before = `main` 6d693dc, after =
`feat/bigdim` 68ecd57; on AC, other builds running at the same time; a query over 60 s is
refused). Every answer is identical before and after where both answer, in every round, and the
variants' queries equal the reference evaluator in process at 200,000 sales (all but S12, which
the reference refuses at its work cap).

`bigdim` (2 M customers), ms:

| Query | Start: before → after | Cold: before → after | Warm: before → after |
|---|---:|---:|---:|
| B01 Segment slicer (TREATAS) on a bar by category | 1,779 → 364 | 21.9 → 17.3 | 0.85 → 0.57 |
| B02 `CALCULATE` with a filter on an attribute | 1,770 → 349 | 56.3 → 44.8 | 0.72 → 0.40 |
| B03 By country, with `DISTINCTCOUNT` | 1,878 → 444 | 181 → 149 | 0.80 → 0.48 |
| B04 Cities of one country | 1,783 → 402 | 67.8 → 42.8 | 1.80 → 1.47 |
| B05 Table by customer name (`TOPN 501`) | 2,661 → 1,131 | 303 → 208 | 90.4 → 74.5 |
| B06 Between slicer on the key (Desktop's form) | 4,389 → 932 | 2,017 → 68.7 | 1,907 → 25.1 |
| B07 `CALCULATE` with a range on the key | 3,892 → 895 | 1,517 → 37.2 | 1,502 → 24.6 |
| B08 Segment × age band, year slicer | 1,844 → 450 | 115 → 77.7 | 1.91 → 1.45 |
| B09 `AVERAGEX` over the customers by segment | 4,331 → 1,346 | 1,743 → 453 | 0.53 → 0.46 |
| B10 Customers over a threshold | 8,248 → 1,352 | 5,312 → 444 | 5,135 → 332 |
| B11 `SUMX` with `RELATED` to the customers | refused → 395 | refused → 55.8 | refused → 0.36 |
| B12 Slicer on three customer names | 3,222 → 1,781 | 24.4 → 18.8 | 10.0 → 6.59 |
| B13 Active customers by segment in 2025 | 1,701 → 372 | 91.3 → 59.6 | 0.90 → 0.64 |
| B14 A city's customer table (`TOPN 501`) | 3,022 → 1,512 | 773 → 539 | 71.3 → 43.0 |

`skew` (100,000 products, 1 M customers, 3.3 M order numbers), ms:

| Query | Start: before → after | Cold: before → after | Warm: before → after |
|---|---:|---:|---:|
| S01 By category (skewed products) | 337 → 271 | 5.90 → 5.93 | 0.53 → 0.50 |
| S02 Table by product (`TOPN 501`) | 410 → 373 | 61.5 → 65.1 | 6.42 → 7.46 |
| S03 Distinct orders and customers | 1,538 → 1,715 | 0.69 → 0.67 | 0.40 → 0.35 |
| S04 By month: sales, distinct orders | 1,595 → 1,734 | 34.4 → 37.9 | 0.70 → 0.49 |
| S05 The biggest and a tiny product | 462 → 377 | 96.6 → 42.2 | 53.6 → 5.72 |
| S06 Slicer on the three biggest products | 352 → 322 | 7.91 → 7.15 | 0.88 → 0.81 |
| S07 Table by order number (`TOPN 501`) | 1,808 → 2,058 | 261 → 300 | 162 → 187 |
| S08 Store × category in 2024 | 321 → 290 | 10.7 → 9.71 | 5.40 → 7.23 |
| S09 `SUMX` with `RELATED` over 100,000 prices | 279 → 269 | 11.7 → 11.8 | 0.44 → 0.42 |
| S10 Table by customer with distinct orders (`TOPN 501`) | refused → 2,591 | refused → 467 | refused → 61.8 |
| S11 `FILTER` on rare quantities | 305 → 329 | 78.1 → 72.1 | 84.1 → 72.0 |
| S12 `RANKX` over 100,000 products (`TOPN 501`) | 11,266 → 764 | 11,209 → 472 | 5.83 → 5.65 |
| S13 By segment, anonymous sales included | 692 → 341 | 25.5 → 24.0 | 0.53 → 0.44 |
| S14 Share of total by year × category | 292 → 265 | 5.64 → 5.35 | 0.70 → 0.53 |

- The worst cold query of `bigdim` goes from 5.3 s (B10; B11 refused) to 0.54 s (B14), of `skew`
  from 11.2 s (S12; S10 refused) to 0.47 s. Peak memory of the `skew` session 3.24 → 1.24 GB (the
  distinct counts of many groups no longer try one bitmap per group).
- **Start** on `bigdim` goes from 1.7–4.4 s to 0.35–1.8 s: the first query built the relationship
  map of 2 M keys by hashing them (now a table indexed by key for whole-number keys in a dense
  range), and a column's sort ranks compared two copies of the values per comparison (a `MAX` of
  `Ventes[ClientKey]` took 2.4 s, now 0.39 s; on the standard 10 M file's 1 M customers
  0.97 → 0.18 s). `S03`, `S04` and `S07` start at ~1.7 s: reading the 3.3 M order numbers'
  dictionary (1.5 s), unchanged.
- Within noise (±15 % here): S02, S03, S04, S07, S08 warm; nothing in the changes touches them.
- What remains slowest: the `TOPN 501` tables by customer name (B05, B14: groupings by a 2 M-value
  column, 0.2–0.5 s cold) and the threshold over 2 M customers (B10, 0.44 s: a table of 2 M values
  and one grouped scan by customer).
- **The standard bench, same build**: 22/22 identical in every round. In an A/B against `main` on
  the same files, Q13 (`RANKX` over the products) at 10 M goes 13.9 → 8.6 ms cold (one scan of the
  products per cell no longer), and warm answers 0.4–0.5 → 0.3–0.4 ms (validation and evaluator
  setup). Start is unchanged within noise.

Exactness tests (`crates/engine/src/preview_eval_bigdim_tests.rs`): the variants' queries against the
reference evaluator, cold and warm. The reference path is quadratic for some of them (S12's
`RANKX` over every product: products² × sales row visits; context transition over 70,000
customer keys), so a debug build (`cargo xtask ci`) checks smaller data: 6,000 sales and 200
products for `skew`, the tables of values over 3,000 customers (`RELATED` stays at 70,000). The
full sizes run with `cargo test --release -p bicraft-engine bigdim_tests` (9 s for the module
after the release build, 2026-10-29; a debug build took 260-440 s per test).

In process (`variant_micro`, 4 M sales) and on a large model (`query_overhead_micro`: 200 extra
tables, 2,000 measures; a card query 4.27 → 0.56 ms, a constant 1.33 → 0.22 ms), see
[storage engine](storage-engine.md), "Big dimensions, skewed data and per-query costs".

### Data nobody tuned for (2026-12-23)

The sales star above has one shape, and most of the engine's fast paths were written while looking at
it. `cargo xtask engine-bench unseen` (`xtask/src/engine_unseen.rs`) asks the same kinds of questions of
seventeen other models, drawn from a seed, and puts every query beside its *like*: the same question, over
about as many groups, on the sales star of the same size. The time per row of facts read then says where
a fast path stops at the edge of the star.

**The models** (`engine_unseen/models.rs`). The kind says how the tables are related; the seed draws the names,
the sizes, the number of distinct values, the numbers, texts and dates of each column. The order of
the rows (none, nearly sorted by day, sorted by day, sorted by another column), the blanks (none, 2 %, 30 %, 95 %),
the texts (short, a hundred characters equal but for the last ones, accented, pairs equal but for their
case, 32 hexadecimal digits), the numbers (small, below zero, tiny, very large, four exact decimals)
and the keys (dense, far apart, text) are dealt from shuffled decks, so every seed holds each of them.

| Kind | What it is | How it is related |
|---|---|---|
| `ledger` | accounting entries, documents of a few lines | accounts under classes |
| `sensors` | readings with a moment, devices in turn, codes 95 % blank | devices under sites |
| `events` | an event log: identifiers and sessions almost all distinct, long pages | users; no date table |
| `stock` | stock levels, and movements | two facts; items under families under departments |
| `survey` | answers from 1 to 10, 95 % of the comments blank | respondents in several panels, through a table filtered both ways |
| `wide` | 201 columns of every type | none |
| `orders` | orders, shipments and returns | three facts that share a calendar, products, customers |
| `tasks` | tasks opened, due and closed | three dates on one calendar, two inactive |
| `members` | contributions | a dimension of four times the rows of the facts, 3 % of the keys missing from it |
| `staff` | hours worked | a parent-child table with its path and levels |
| `zones` | sales by zone | many to many with the people who cover the zones |
| `claims` | insurance claims | a policy in six missing from its table, a provider in ten blank |
| `calls` | telephone calls | cells filtered by their calls (both directions), cells under areas |
| `meters` | half-hourly readings, an index that only grows | a second small fact, the weather of each day |
| `captures` | a register of thirty to fifty years: two coordinates with nearly a value for each row, names made from one another, −1 for a cloud nobody measured | places, a few satellites |
| `gauges` | readings of 44 kinds in one column, no hour from some sources, a mark on 0.2 % of the rows that every measure leaves out | stations, four in five without a row |
| `freight` | bookings of freight, addresses of mail, a reference in three parts | nine tables, three of them behind others; ports reached by where a booking leaves from and, inactive, by where it goes |

**Traits of real data (2026-12-25, G808).** The last two kinds and what follows come from the three real sets of the comparison with
other engines, which the first fourteen kinds did not resemble enough. One calendar in four has thirty to fifty years, whose facts grow in
number and miss most of a year; one column of small numbers in five has −9999 in one row of 10 to 1,000. **Every model and question of
every seed changed with the commit that says G808**: figures before and after it do not compare.

**The queries** (`engine_unseen/asks.rs`): 30 for each model, of 50 kinds, written as the DAX a visual sends
(filter tables, one `SUMMARIZECOLUMNS`, the first 502 rows in order): totals, groupings by one to four
columns, a matrix with its totals, list, range and text slicers, all but some values, not blank, a top 10 filter, a
filter on a measure, tables by a column of many values, ranks, year to date, last year, rolling and running
totals, the last value of a month, distinct counts, ratios, shares, `SUMX` with `RELATED`, `FILTER` and `IF`,
averages per member, medians, percentiles, deviations, detail rows, `USERELATIONSHIP`, two facts in one
visual, many-to-many and parent-child filters; since G808 the largest rows of a table of facts, alone and under a slicer, its rows past
a number by `FILTER`, a rank among the members that pass a condition, measures three deep, a running total by month and its
share, a range on two coordinates, a text looked for in an identifier; then two tables by columns of many values, whatever the number of
pairs they could make.

**The forms added (2026-12-25, G832)** (`engine_unseen/forms.rs`): what the public benches ask and the thirty questions did not. A text transformed in the query, then grouped by
(first letters, upper case, the domain of an address, a piece between two marks, the hour of a moment); a page deep in a list or a ranking; every table joined, most of them filtered; a dimension reached
by two ways; 30 to 90 measures at once; one identifier; a text that does not contain a piece; groups kept by their count; how many members have so many rows; members without a row; the
three best of each group; a condition on one table or another; the rows above the average of their group. Each model has those it offers, once. `answers` compares them with the general evaluator like the others;
`run`, which needs a like on the sales star for each question, does not ask them. The model `freight` came with them; the sixteen others and their thirty questions did not change.

**The questions composed at random (2026-12-26, G870)** (`engine_unseen/compose.rs`): the forms above are a list, and an engine can be tuned to a list. `--questions composed` asks, of the same models, twenty questions a model that
a seed puts together from pieces: columns to group by, as they are or made in the query (letters of a text, a part of a date, bands of a number); sums, counts, averages, expressions of one to four operations on each row, under conditions
or not; a value for each member then folded, a share of a total, a rank, last year's, the year to date; filters on the facts, on a table around, by a piece of text, by a computed value; then the groups kept, the order and the number of rows.
A composition that DAX and SQL would not mean alike is refused by a rule, never by hand. `models` lists them, `answers` compares them with the general evaluator, and `run` times each beside the plain sum by a column of about as many values as its
first key on the sales star. What the report tells is the spread, and which pieces the slow questions have in common.

**Seeds.** The development seeds are 1, 2, 3 and those looked at since (`DEVELOPMENT_SEEDS`, `xtask/src/engine_unseen.rs`): use them while working on the
engine. A run that judges it draws a new one, which it prints (`run` and `answers` without `--seed`).

**Answers first.** Only the engine's tests reach the general evaluator, so
`preview_eval_unseen_tests.rs` draws the same models and queries on fewer rows, writes the CSV files, loads,
saves and opens the model again, and compares every answer, cold, warm and on one thread. The general evaluator can
share a fault with the storage engine, so the blank members and the sums through inactive relationships are compared
with the rows of the files (G687). Two models run in
the gate, all of them every night (`cargo xtask heavy`), the answers only. Under 1,000 rows, where nothing is timed, a calendar has
three years at most and the second column of a question of dates 25 values at most: the general evaluator visits every day for each
day it compares with each day, and a running total over the eight years of `members` took it over three minutes for 75 facts. From
1,000 rows on nothing changes.

```text
cargo xtask engine-bench unseen models --seed 1                 # what a seed draws
cargo xtask engine-bench unseen answers [--seed S] [--rows 4000] [--release]
cargo build --release -p bicraft-cli
cargo xtask engine-bench unseen run --bin <target-dir>/release/bicraft-cli --work <dir> [--seed S]
cargo xtask engine-bench unseen file --pbix FILE.pbix --name NAME --bin ... --work <dir>
cargo xtask engine-bench unseen report --work <dir>
```

*Cold* and *warm* are those of [the regimes above](#regimes-and-harness), median of five (fewer once they took
12 s together), without report aggregations; a query gets 30 s, its columns once loaded. `file` draws the
queries over any PBIX file, beside a star of as many rows.

**Results, seed 1** (2026-12-23, a cloud machine of 4 cores, Intel Xeon at 2.1 GHz, 15 GB, Linux, nothing else
running; the release build of commit `10646c33`). Four threads, cold, the median query of each model, in
nanoseconds for each row of facts read; *over 3 times* counts the queries past three times their like and
2 ms, *stopped* those past 30 s:

| Kind | 1 M: ns a row | On the star | Over 3 times | Stopped | 10 M: ns a row | On the star | Over 3 times | Stopped |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `ledger` | 4.1 | 3.0 | 2 of 26 | 0 | 1.9 | 1.2 | 3 of 24 | 0 |
| `sensors` | 13.1 | 3.8 | 12 of 26 | 0 | 5.9 | 1.5 | 11 of 24 | 1 |
| `events` | 14.2 | 3.4 | 9 of 26 | 1 | 6.4 | 1.6 | 11 of 24 | 1 |
| `stock` | 4.3 | 3.1 | 3 of 26 | 0 | 1.5 | 1.2 | 2 of 26 | 0 |
| `survey` | 6.6 | 3.7 | 10 of 26 | 0 | 4.3 | 1.9 | 11 of 26 | 3 |
| `wide` | 8.0 | 3.0 | 7 of 26 | 1 | – | – | – | – |
| `orders` | 8.4 | 2.5 | 7 of 26 | 1 | 2.8 | 1.3 | 6 of 26 | 1 |
| `tasks` | 2.6 | 2.2 | 3 of 26 | 0 | 1.3 | 1.2 | 2 of 24 | 0 |
| `members` | 19.7 | 3.5 | 14 of 26 | 0 | 9.7 | 1.5 | 11 of 24 | 0 |
| `staff` | 4.9 | 4.1 | 2 of 26 | 0 | 1.8 | 1.6 | 2 of 26 | 2 |
| `zones` | 21.9 | 3.3 | 11 of 26 | 0 | 12.2 | 1.3 | 12 of 26 | 0 |
| `claims` | 10.0 | 4.5 | 8 of 26 | 1 | 4.6 | 1.6 | 9 of 24 | 1 |
| `calls` | 14.6 | 3.8 | 11 of 26 | 0 | 3.8 | 1.5 | 7 of 26 | 0 |
| `meters` | 3.5 | 3.0 | 1 of 26 | 0 | 1.4 | 1.4 | 1 of 26 | 0 |

`wide` is not at 10 M rows: at 2.5 M rows (500 M cells) its load passes the machine's 15 GB. At 10 M rows the
tables by columns of many values ran on seven of the models.

- **No answer is wrong.** Every one is the same cold, warm, on one thread and on four. Against the general
  evaluator: 4,368 comparisons at 2,000 rows (seeds 1, 268551, 417093, 903377) and 1,935 at 100,000 rows (268551,
  640218), where it gave up on 83 queries past 20 s each. One difference is kept, as
  [G285](../gaps-open.md#g285-every-fast-path-gives-the-general-evaluators-answer-2026-12-23) keeps it: two sums of doubles
  equal but for their last digit may swap places in a ranking.
- **The usual query costs more than on the star, and not much more.** At 1 M rows the median query costs 1.5 times its
  like with seed 1 and 2.1 times with a seed drawn to judge (274684, below); 1.3 times at 10 M rows (seed 1). A
  fifth to a third are faster than theirs. On one thread, 1.4, 1.9 and 1.2 times.
- **The slow end is far behind.** One query in ten costs over 12 times its like at 1 M rows (26 times with seed
  274684) and 21 times at 10 M. At 10 M rows 88 of 326 queries cost over 3 times their like, 9 were stopped at 30 s
  and one was refused. The causes were found by changing one property of the data at a time.
- **The star has the same holes.** Its 22 queries do not ask for them. `SUMX(Ventes, IF(Ventes[Montant] > 1000,
  Ventes[Quantite], 0))` by product takes 19.6 s there at 1 M rows, and the app shows an error in its place.

**One property at a time** (one table of 1 M rows made for this, 4 threads, cold, median of three):

| Query | On the fast path | Off it |
|---|---:|---:|
| Sum of a product of doubles by month: 250,000, 1 M, 10 M combinations of values | 705 ms, 138 ms | 25 ms |
| The same product of exact numbers | | 2.1 ms |
| Sum by 151,130 groups at 10 M rows: a Currency, then a double | 36 ms | stopped |
| The double by 127,764 groups | | 279 ms |
| Sum of a double by month: 5,000 distinct values, then 200,000 | 2.9 ms | 39 ms |
| By seller: one seller for a zone, then two (many to many) | 1.7 ms | 23 ms |
| `RANKX(ALLSELECTED(town))`: no blank town, then 30 % | 4.2 ms | 107 ms |
| Text that contains "12": 3,000 texts, then 1 M | 4.3 ms | 516 ms |
| Average per member: 100,000 members, then 1 M | 80 ms | 427 ms |
| Whole-number product: total under 9 × 10^15, then past it | 42 ms | 761 ms |
| By 600 × 12 values, then 600 × 3,000, first 502 rows | 4.4 ms | 200 ms |
| By 150 × 100,000 values, then 600 × 100,000 (1 M pairs exist in both) | 522 ms | stopped |
| Rolling 28 days and running total by day: Currency, then doubles, 5,000 distinct values | 13 and 80 ms | 14 and 80 ms |
| The same two, 500 distinct values: Currency, then doubles | 15 and 81 ms | 44 and 481 ms |
| `SUMX(FILTER(T, T[c] > k), …)` in 50 cells: `c` of 60,000 distinct values, then 70,000, then 1 M | 8.8 ms | 421 ms, 1.29 s |
| `CALCULATE(SUM(…), T[c] > k)` by 48 months: `c` of 5,000 distinct values, then 60,000, then 1 M | 31 ms | 93 ms, 1.29 s |
| 20,000 whole keys: following each other, then 7,001 apart (whole query; peak memory) | 5 ms, 29 MB | 369 ms, 640 MB |

What each comes from, and the slowest queries, are in
[G490](gaps-done.md#g490-the-engine-on-data-it-was-not-tuned-for-2026-12-23-closed-2027-01-01).

**The same results by question, seed 1**, 4 threads, cold: the median query of each kind, then the worst of those that
lose over 2 ms. `report --over 0` lists every query, with the path it took:

| Asks | 1 M: ns a row | On the star | Times | Worst | 10 M: ns a row | On the star | Times | Worst |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| SUMX with RELATED | 336 | 1.8 | 186 | 186 | 150 | 0.8 | 198 | 198 |
| members through both directions | 32.4 | 2.0 | 16.3 | 22.3 | 40.3 | 1.3 | 31.2 | 54.2 |
| many to many | 28.9 | 2.5 | 15.8 | 25.6 | 21.7 | 1.1 | 21.4 | 30.0 |
| SUMX of a product | 15.4 | 2.4 | 5.1 | 222 | 12.3 | 1.1 | 6.7 | 708 |
| year to date | 12.6 | 4.6 | 2.7 | 14.5 | 2.8 | 0.9 | 2.5 | 9.6 |
| by three columns | 21.2 | 5.0 | 2.7 | 11.8 | 5.4 | 1.8 | 2.6 | 10.3 |
| list slicer | 7.3 | 2.4 | 2.6 | 37.6 | 3.2 | 1.3 | 3.3 | 94.0 |
| table of columns of many values | 173 | 17.0 | 2.6 | 522 (stopped) | 31.1 | 4.7 | 4.7 | 500 (stopped) |
| by one column | 5.9 | 2.2 | 2.3 | 9.3 | 2.2 | 1.5 | 1.8 | 18.9 |
| ratio of two sums | 7.8 | 3.2 | 2.3 | 12.3 | 3.4 | 1.7 | 1.8 | 8.5 |
| least, largest, average | 9.7 | 5.0 | 2.3 | 4.0 | 4.9 | 2.8 | 1.3 | 5.5 |
| blanks counted | 2.8 | 1.5 | 2.3 | 7.2 | 1.0 | 0.9 | 1.7 | 39.0 |
| average per member | 153 | 76.5 | 2.3 | 17.1 | 204 | 94.7 | 2.0 | 31.7 (stopped) |
| rolling 28 days | 40.5 | 19.0 | 2.1 | 6.8 | 4.6 | 2.6 | 1.8 | 5.8 |
| by two columns | 7.9 | 5.4 | 2.0 | 12.0 | 5.6 | 1.9 | 3.4 | 11.4 |
| share of the total | 3.3 | 1.7 | 1.9 | 17.5 | 1.2 | 0.9 | 1.2 | 5.3 |
| inactive relationship | 4.1 | 2.2 | 1.9 | – | 2.1 | 1.5 | 1.4 | 1.4 |
| table by many values, largest first | 8.0 | 3.9 | 1.7 | 60.6 | 2.9 | 1.5 | 1.7 | 230 (stopped) |
| text that contains | 2.9 | 2.3 | 1.6 | 1041 | 1.7 | 1.3 | 1.7 | 2140 |
| not blank | 3.2 | 2.1 | 1.6 | 3.0 | 1.5 | 1.1 | 1.3 | 2.0 |
| rank | 2.2 | 1.7 | 1.6 | 29.7 | 0.9 | 0.9 | 1.0 | 21.2 |
| filter on a measure | 10.2 | 6.4 | 1.5 | 9.8 | 5.1 | 3.1 | 1.5 | 14.9 |
| last value of the month | 5.2 | 3.7 | 1.5 | 10.4 | 1.7 | 1.3 | 1.2 | 4.4 |
| top 10 filter | 4.3 | 3.5 | 1.4 | 12.7 | 1.1 | 0.9 | 1.1 | 9.3 |
| detail rows | 0.6 | 0.3 | 1.4 | – | 0.1 | 0.0 | 1.2 | 1.6 |
| distinct count by a column | 2.8 | 2.0 | 1.4 | 48.1 | 1.3 | 1.2 | 1.0 | 98.9 |
| two slicers | 3.2 | 2.6 | 1.2 | 19.7 | 1.7 | 1.4 | 1.3 | 38.1 |
| by four columns | 72.4 | 21.1 | 1.2 | 9.4 | 12.0 | 4.6 | 4.7 | 542 (stopped) |
| matrix with its totals | 4.9 | 4.2 | 1.2 | 63.3 | 1.7 | 1.2 | 1.4 | 70.8 |
| two facts | 2.5 | 2.6 | 1.2 | – | 0.8 | 1.3 | 0.6 | – |
| last year | 3.7 | 3.2 | 1.2 | 4.2 | 0.8 | 1.0 | 1.0 | 4.4 |
| distinct count | 0.3 | 0.4 | 1.1 | – | 0.0 | 0.0 | 1.0 | – |
| standard deviation | 4.5 | 19.9 | 1.1 | 133 | 2.0 | 10.2 | 1.1 | 141 |
| card: sum, average, rows | 1.8 | 1.4 | 1.1 | 10.9 | 0.6 | 0.7 | 0.8 | 3.2 |
| all but some values | 3.7 | 2.6 | 1.1 | 18.0 | 1.7 | 1.3 | 1.3 | 25.1 |
| under a parent | 7.4 | 7.2 | 1.0 | – | 2.4 | 5.5 | 0.4 | – |
| SUMX of a FILTER | 4.5 | 146 | 1.0 | 28.8 | 2.4 | 42.4 | 1.0 | 56.5 |
| distinct count by month | 1.9 | 2.3 | 0.9 | 3.7 | 1.2 | 1.3 | 1.2 | 3.7 |
| range slicer | 2.2 | 2.3 | 0.9 | – | 1.2 | 1.5 | 0.8 | 1.4 |
| median, percentile | 126 | 177 | 0.6 | 2.8 | 112 | 159 | 0.6 | 1.5 |
| running total | 31.9 | 131 | 0.2 | 4.1 | 4.1 | 14.6 | 0.3 | 3.6 |
| SUMX of an IF | 41.0 | 597 | 0.1 | 54.9 | 37.6 | 183 | 0.2 | 2.7 |

**Open data, a last check.** Three public data sets, downloaded for this and not kept in the repository, each beside a
star of as many rows (`file`, seed 1, 26 queries, 4 threads):

| Data | Licence | Rows | Median, times the star | Over 3 times (and 2 ms) |
|---|---|---:|---:|---|
| Flights from New York in 2013 with their airlines, airports, planes and weather ([nycflights13](https://pypi.org/project/nycflights13/) 0.0.3), a calendar added | CC0 | 336,776 | 0.9 | none; a table by airport, day and hour is refused (cause 3) |
| Cities of the world, from [GeoNames](https://www.geonames.org/) by [cities.json](https://www.npmjs.com/package/cities.json) 1.1.67 | CC BY 4.0 | 172,220 | 1.4 | 7: a `SUMX` of a `FILTER` over the coordinates, which are doubles, 0.84 s (361 times, cause 1); averages per name, 0.81 s (cause 5). Also stopped: one table by columns of many values, as its like on the star (cause 3) |
| Bird strikes of the U.S. Federal Aviation Administration, in [vega-datasets](https://www.npmjs.com/package/vega-datasets) 3.3.1 | U.S. government work, public domain | 10,000 | 0.8 | none |

**A seed drawn to judge: 274684**, 1 M rows, the same machine and build, run once, after the causes had been listed
from seed 1:

| Threads | Median, times the star | One in four over | One in ten over | Over 3 times (and 2 ms) | Stopped | Refused |
|---:|---:|---:|---:|---:|---:|---:|
| 4 | 2.1 | 6.1 | 26 | 138 of 364 | 6 | 3 |
| 1 | 1.9 | 4.2 | 18 | 117 of 364 | 6 | 3 |

It is worse than seed 1: one seed alone says little. Its slowest queries are causes 1, 3, 10 and 14 of the gap again
(12.5 s for a `SUMX` of a product, 4.9 s for a table by columns of many values), and one that seed 1 had not brought
out: a filter on a fact column of many distinct values, done again for each cell (cause 4). Having been looked at, this
seed no longer judges anything: the next run draws another.

**Before and after the speed lots, seed 330565** (2026-12-24, 1 M rows; a cloud machine of 4 cores, Intel Xeon at
2.3 GHz, 15 GB, Linux, nothing else running). Release builds of commits `8af379790`, before the four speed lots, and
`8f2c214f0`, after them, timed by the same `xtask`, in turns model by model, the first one alternating. Both read
the same file for each model: written once from the seed (one SHA-256 of its CSV files), loaded by the first build.

Before the timings, the answers of the second build against the general evaluator: 1,080 comparisons at 4,000 rows and
969 at 100,000, none wrong; it gave no answer in time, or refused, 4 and 41 queries.

| 364 queries, cold | 4 threads: before | After | 1 thread: before | After |
|---|---:|---:|---:|---:|
| Median, times the like on the star | 1.83 | 1.72 | 1.72 | 1.64 |
| One in ten over, times the like | 24 | 16 | 18 | 15 |
| Over 3 times (and 2 ms) | 109 | 97 | 102 | 98 |
| Median, ms | 4.7 | 4.6 | 8.8 | 7.7 |
| One in ten over, ms | 169 | 81 | 186 | 121 |
| Slowest, ms | stopped | 1,566 | stopped | 2,721 |
| Stopped at 30 s | 6 | 0 | 6 | 0 |
| Refused | 7 | 2 | 7 | 2 |

Each build is set beside its own times on the star, which gained too. Of the 357 queries that both builds
answered or were stopped at, on 4 threads: the median gain is ×1.07 (×1.38 for the 138 that took over 10 ms, ×2.6 for
the 51 over 100 ms), 130 are faster by more than 20 %, **none is slower** by more than 20 % and 10 ms. On one thread:
×1.06, 115 faster, none slower. The runs suspected at first, 3 on 4 threads, 8 on one and 9 likes, were timed again
three times in turns, and none was slower each time. Two averages per member of the star lose less than that, each
time: by month 99 → 116 ms, by subcategory 101 → 113 ms.

| Kind | Times the star | Over 3 times | Cold median, ms | Cold, one in ten over, ms | Stopped or refused | Median gain | Peak, MB |
|---|---:|---:|---:|---:|---:|---:|---:|
| `ledger` | 1.3 → 1.3 | 2 → 2 | 2.2 → 2.1 | 19.3 → 13.9 | 1 → 1 | ×1.05 | 295 → 270 |
| `sensors` | 1.8 → 1.8 | 10 → 8 | 6.4 → 3.8 | 42.1 → 27.3 | 0 → 0 | ×1.09 | 254 → 211 |
| `events` | 2.2 → 2.0 | 8 → 6 | 4.7 → 6.1 | 386 → 165 | 1 → 0 | ×1.02 | 1,022 → 702 |
| `stock` | 1.4 → 1.3 | 3 → 1 | 1.4 → 1.5 | 592 → 20.7 | 1 → 0 | ×1.04 | 1,368 → 173 |
| `survey` | 8.6 → 5.2 | 14 → 15 | 79.3 → 47.7 | 1,162 → 652 | 2 → 1 | ×1.55 | 896 → 883 |
| `wide` | 1.6 → 1.8 | 7 → 6 | 5.0 → 5.6 | 246 → 217 | 2 → 0 | ×1.06 | 3,287 → 1,927 |
| `orders` | 2.7 → 1.7 | 11 → 8 | 12.7 → 7.1 | 491 → 76.1 | 0 → 0 | ×1.31 | 1,188 → 699 |
| `tasks` | 1.1 → 1.1 | 1 → 1 | 2.2 → 2.2 | 91.6 → 26.2 | 0 → 0 | ×1.04 | 142 → 80 |
| `members` | 2.8 → 2.7 | 8 → 8 | 2.3 → 1.7 | 332 → 37.5 | 2 → 0 | ×1.19 | 3,994 → 534 |
| `staff` | 1.7 → 1.5 | 6 → 5 | 2.6 → 2.9 | 169 → 78.7 | 1 → 0 | ×1.07 | 2,425 → 366 |
| `zones` | 4.0 → 3.1 | 13 → 13 | 5.7 → 5.5 | 131 → 94.9 | 0 → 0 | ×1.02 | 183 → 185 |
| `claims` | 1.2 → 1.2 | 8 → 7 | 4.9 → 4.8 | 45.2 → 153 | 2 → 0 | ×1.11 | 1,509 → 1,564 |
| `calls` | 2.7 → 2.5 | 12 → 12 | 12.6 → 9.3 | 58.6 → 43.5 | 0 → 0 | ×1.05 | 241 → 162 |
| `meters` | 1.9 → 1.7 | 6 → 5 | 6.9 → 6.0 | 157 → 74.0 | 1 → 0 | ×1.06 | 505 → 271 |

4 threads, 26 queries a model; a query stopped counts for its 30 s, a refused one for none, which is why `claims`, where two
refused queries now take 0.15 and 0.30 s, looks slower at its slow end. What each cause of the list became is in
[G490](gaps-done.md#g490-the-engine-on-data-it-was-not-tuned-for-2026-12-23-closed-2027-01-01).

**A second new seed, 660947**, the same day, machine, builds and method. Thirteen models: **`orders` could not be
loaded by either build**, killed past 13 GB while saving a file made of 80 MB of CSV
([G652](../gaps-open.md#g652-a-pbix-over-whole-number-keys-far-apart-is-refused-or-takes-all-the-memory-2026-12-24)).
Answers of the second build against the general evaluator, the fourteen models: 1,080 comparisons at 4,000 rows and 978
at 100,000, none wrong; 4 and 38 queries without an answer from it.

| 338 queries, cold | 4 threads: before | After | 1 thread: before | After |
|---|---:|---:|---:|---:|
| Median, times the like on the star | 1.64 | 1.48 | 1.69 | 1.45 |
| One in ten over, times the like | 25 | 18 | 24 | 20 |
| Over 3 times (and 2 ms) | 108 | 86 | 101 | 90 |
| Median, ms | 5.3 | 4.0 | 8.8 | 7.4 |
| One in ten over, ms | 242 | 120 | 323 | 146 |
| Slowest, ms | stopped | 5,809 | stopped | 9,784 |
| Stopped at 30 s | 6 | 0 | 6 | 0 |
| Refused | 3 | 0 | 3 | 0 |

Of 335 queries, on 4 threads: median gain ×1.12 (×1.32 for the 123 over 10 ms, ×3.3 for the 47 over 100 ms), 143 faster by
more than 20 %, none slower by more than 20 % and 10 ms. On one thread ×1.06, 133 faster, none slower: 11 suspected at
first and 2 likes, and one like on 4 threads, were timed again in three turns, and none was slower each time.

| Kind | Times the star | Over 3 times | Cold median, ms | Cold, one in ten over, ms | Stopped or refused | Median gain | Peak, MB |
|---|---:|---:|---:|---:|---:|---:|---:|
| `ledger` | 2.3 → 2.5 | 12 → 10 | 19.1 → 13.6 | 112 → 74.7 | 0 → 0 | ×1.07 | 259 → 242 |
| `sensors` | 1.2 → 1.3 | 7 → 4 | 6.1 → 5.1 | 72.1 → 22.0 | 0 → 0 | ×1.22 | 200 → 176 |
| `events` | 3.1 → 2.0 | 13 → 11 | 9.3 → 8.6 | 211 → 134 | 2 → 0 | ×1.15 | 287 → 372 |
| `stock` | 1.0 → 1.1 | 1 → 1 | 1.8 → 1.7 | 11.2 → 10.9 | 0 → 0 | ×1.06 | 105 → 97 |
| `survey` | 14.9 → 11.8 | 15 → 14 | 45.7 → 49.6 | 10,259 → 4,491 | 2 → 0 | ×1.45 | 2,863 → 1,260 |
| `wide` | 1.3 → 1.5 | 5 → 4 | 4.0 → 4.0 | 557 → 221 | 2 → 0 | ×1.01 | 4,337 → 2,975 |
| `tasks` | 1.4 → 1.1 | 2 → 3 | 2.2 → 2.1 | 12.9 → 9.9 | 0 → 0 | ×1.06 | 263 → 106 |
| `members` | 3.3 → 2.9 | 12 → 11 | 5.2 → 3.2 | 242 → 137 | 1 → 0 | ×1.21 | 3,709 → 1,277 |
| `staff` | 2.4 → 1.4 | 7 → 5 | 5.4 → 4.6 | 4,085 → 115 | 2 → 0 | ×1.22 | 2,459 → 231 |
| `zones` | 1.2 → 1.3 | 8 → 8 | 3.2 → 3.3 | 136 → 90.8 | 0 → 0 | ×0.98 | 233 → 210 |
| `claims` | 1.6 → 1.2 | 10 → 4 | 7.1 → 5.6 | 1,208 → 114 | 0 → 0 | ×1.19 | 1,576 → 326 |
| `calls` | 1.6 → 1.5 | 11 → 5 | 6.1 → 3.5 | 179 → 57.6 | 0 → 0 | ×1.07 | 2,675 → 676 |
| `meters` | 1.7 → 1.4 | 5 → 6 | 3.7 → 2.4 | 39.6 → 31.5 | 0 → 0 | ×1.27 | 402 → 464 |

**The answers of the two builds**, both seeds, 702 queries and their likes: the same, but for the last digits of
sums of doubles (5·10⁻¹³ of the value at most) in two queries of the models, `stock 07` of 330565 and `staff 24` of 660947, and seven
of the star. The general evaluator, asked over the same 1 M rows, gives the second build's values to the last bit each
time. One shows in a report without a format: `SUMX(Ventes, IF(Ventes[Quantite] > 5, Ventes[Montant], 0))` for December 2024
was 15061709.46 and is 15061709.45999992 ([G493](gaps-done.md#g493-the-last-bit-of-a-sum-of-doubles-depends-on-the-way-it-is-added-2026-12-24-closed-2026-12-24)).

**Queries the list of causes was made from**, asked again of each build, three turns, 1 M rows, 4 threads, cold, ms:

| Query | Before | After |
|---|---:|---:|
| Star, `SUMX` of an `IF` on the amount, by product (cause 1) | 14,223–15,646 | 24–26 |
| The same by month (cause 1) | 1,253–1,324 | 22–25 |
| Star, `SUMX` of a `FILTER` on the amount, by product (cause 4) | 3,571–3,750 | 6.3–7.1 |
| Star, `CALCULATE` with a condition on the amount, by month (cause 4) | 216–225 | 4.9–5.1 |
| `members` of 330565: names that contain "12", of 1 M (cause 6) | 1,585–2,143 | 1,104–1,954 |
| Star, `PERCENTILE.INC` by month (cause 9) | 151–185 | 174–180 |
| `members` of 330565: the first 502 names (cause 10) | 433–471 | 381–406 |
| `members` of 330565: `RANKX(ALLSELECTED(town))`, one town blank (cause 12) | 347–394 | 24–33 |
| Star, a running total by day (cause 13) | 97–115 | 65–69 |

Not run: 10 M rows (seed 811478, below), `orders` of 660947, report aggregations, the canvas. Having been looked at,
these two seeds judge nothing any more.

**Seed 811478, 10 M rows, before and after the speed lots** (2026-12-24): a seed drawn for this run, the same files given
to both builds (commits `8af37979` and `8f2c214f`, release), 4 threads, cold; before → after. A cloud machine of 4 cores
(Intel Xeon at 2.1 GHz, 15 GB, Linux), nothing else running, the build that goes first alternating by model:

| Model | Median, times the star | One in ten over | Median, ms | One in ten over, ms | Stopped or refused | Median gain | Faster by over 20 % |
|---|---:|---:|---:|---:|---:|---:|---:|
| `ledger` | 2.2 → 2.5 | 5.5 → 5.5 | 22.4 → 25.0 | 192 → 109 | 0 → 0 | ×0.95 | 6 of 26 |
| `sensors` | 1.9 → 1.9 | 1469.2 → 7.4 | 26.0 → 20.7 | 30,001 → 178 | 3 → 0 | ×1.07 | 7 of 23 |
| `events` | 2.2 → 3.1 | 12.2 → 13.6 | 38.3 → 41.6 | 1,696 → 1,063 | 2 → 0 | ×0.88 | 4 of 24 |
| `stock` | 1.1 → 1.0 | 3.0 → 2.2 | 7.3 → 6.8 | 17.8 → 30.1 | 2 → 0 | ×1.04 | 4 of 24 |
| `survey` | 2.1 → 1.6 | 66.5 → 45.6 | 48.8 → 40.0 | 893 → 696 | 1 → 0 | ×1.03 | 8 of 25 |
| `orders` | 1.2 → 1.6 | 2.9 → 6.7 | 10.3 → 13.4 | 7,281 → 245 | 2 → 0 | ×0.78 | 3 of 24 |
| `tasks` | 1.4 → 1.2 | 3.5 → 3.0 | 13.5 → 12.4 | 298 → 81.0 | 0 → 0 | ×0.97 | 5 of 26 |
| `members` | 3.0 → 12.6 | 37.5 → 75.3 | 9.6 → 64.3 | 644 → 411 | 1 → 0 | ×0.96 | 7 of 25 |
| `staff` | 1.6 → 1.4 | 42.5 → 8.5 | 15.9 → 15.8 | 6,712 → 329 | 2 → 0 | ×1.05 | 6 of 24 |
| `zones` | 1.4 → 1.3 | 20.6 → 15.7 | 12.9 → 11.9 | 158 → 137 | 0 → 0 | ×1.06 | 3 of 26 |
| `claims` | 0.9 → 1.0 | 5.7 → 4.6 | 9.9 → 13.0 | 314 → 1,190 | 2 → 0 | ×0.99 | 5 of 24 |
| `calls` | 2.2 → 2.8 | 8.9 → 9.7 | 35.0 → 32.7 | 613 → 331 | 0 → 0 | ×1.02 | 3 of 26 |
| `meters` | 1.8 → 1.7 | 1323.6 → 317.5 | 12.0 → 11.0 | 459 → 449 | 0 → 0 | ×1.03 | 9 of 26 |
| All 338 queries | 1.5 → 1.6 | 20.6 → 15.9 | 17.1 → 17.8 | 526 → 329 | 15 → 0 | ×1.01 | 70 of 323 |

The first four columns count every query that gave a time, a stopped one at its 30 s: a query refused before and answered
now is in the second figure only. *Median gain* and *faster* are over the 323 queries both builds answer. A model's
file is written with random ids, so no two loads give the same bytes: each model was loaded once, by the newer build, and
both builds opened that file, checked by its SHA-256; how each build loads is not compared. `wide` did not run: 10 M rows
of 201 columns are 21 GB of CSV, and the save was refused for lack of memory (9,967 MB held, 4,580 MB more needed, a limit
of 10,256 MB on this machine).

- **Answers.** At 4,000 rows the newer build gives the general evaluator's answer to all 1,092 comparisons; at 100,000
  rows to 1,023, the evaluator giving up on 23 queries past 20 s. At 10 M rows the two builds give the same answers but
  for sums of doubles in three questions, apart by 6.5 × 10⁻¹⁴ of the value at most: `calls 07`, and `SUMX` of an `IF`
  by store and by subcategory on the star. For all three the general evaluator, run on the same files, gives the
  newer build's values to the last bit (`calls 07`, one band: 2637188.053161 before, 2637188.0531609436 after and by the
  evaluator).
- **What no longer stops.** 9 queries were stopped at 30 s and 6 refused; all 15 answer now, in 21 ms to 2.9 s. 14 are
  tables by columns of many values.
- **The usual query is no faster.** Over the 323 queries: median gain ×1.01, geometric mean ×1.03, 70 faster by over
  20 %; median 15.9 → 16.3 ms, one in ten over 314 → 213 ms, all together 95.1 → 33.4 s cold. Warm, the median goes from
  0.43 to 0.88 ms.
- **Slower.** 52 are slower by over 20 %, most by a few milliseconds: 15 of `orders`, 11 of `events`, 9 of `members`.
  Eight models were run three more times, whole sessions, the builds in turns. Confirmed, by the medians of the three
  runs, past 20 % and 10 ms:

| Queries | Before, ms | After, ms | Cause |
|---|---:|---:|---|
| `members 18`, `19`, `21`, `23`, `24` | 2.9, 1.7, 0.3, 5.6, 0.2 | 63, 67, 64, 64, 61 | the memory count walks the texts read, below |
| `events 13` to `18` | 31, 50, 36, 44, 17, 32 | 45, 66, 49, 60, 34, 45 | the same |
| `events 22`, `23`, `24` | 6.2, 6.2, 11.6 | 21, 22, 27 | the same |
| `ledger 24`, a distinct count by class | 12.3 | 23.4 | not looked for |
| `claims 01`, an average per member | 1,045 | 1,326 | not looked for |
| `calls 14`, a median and a percentile | 2,791 | 3,530 | not looked for |

  Not confirmed: `orders 21`, `tasks 09`, `survey 16` (5 to 6 % slower over the three runs) and `members 16` (under 10 ms).
- **The memory count.** A file large beside the memory limit is given a memory budget, and what the columns hold is then
  counted at the end of each query. That count then added up the length of every text written out (`cells_bytes`,
  `preview_store_values.rs`), so once one query had written out a column of many texts, every later query paid for it,
  warm ones too (corrected the same day: the size is kept beside the values). Checked on `members` with 2.5 M members: a bare `COUNTROWS` takes 0.1 ms, and about 10 ms after `members 17` when
  `BICRAFT_MEMORY_BUDGET` is set; without a budget, and with the older build either way, there is no such step.
- **Peak memory** of a session, MB: `ledger` 742 → 467, `stock` 1,790 → 772, `tasks` 2,016 → 591, `orders` 1,962 → 727,
  `staff` 2,009 → 785, `survey` 2,490 → 1,292, `meters` 2,545 → 1,759; `events` 2,264 → 2,583; the others within a
  fifth.

**Asked of the star, 10 M rows**, for causes the seed's own questions do not show at their worst; one process for each,
cold, medians of three:

| Query | Before | After |
|---|---:|---:|
| `SUMX(Ventes, IF(Ventes[Montant] > 1000, Ventes[Quantite], 0))` by product | 23.3 s | 233 ms |
| the same by month | 2.72 s | 262 ms |
| `SUMX(FILTER(Ventes, Ventes[Montant] > 1000), Ventes[Quantite])` by product | 18.7 s | 25 ms |
| `CALCULATE([Qte], Ventes[Montant] > 1000)` by month | 265 ms | 19 ms |
| the first 502 pairs of a store and a customer | refused | 1.46 s |
| a whole-number product past 9 × 10^15 by month | 9.7 s | 7.8 s |
| `PERCENTILE.INC` by month | 2.09 s | 2.03 s |
| a running total by day | 122 ms | 81 ms |

Which of the causes are gone: [G490](gaps-done.md#g490-the-engine-on-data-it-was-not-tuned-for-2026-12-23-closed-2027-01-01). This seed has
been looked at and no longer judges anything.

### Groupings through many-to-many relationships (2026-12-24)

Causes 8 and 16 of [G490](gaps-done.md#g490-the-engine-on-data-it-was-not-tuned-for-2026-12-23-closed-2027-01-01): a grouping by a column
that a row of the facts leads to several values of was one scan for each member; it is one scan
([storage-engine.md](storage-engine.md#groupings-where-a-row-counts-for-several-members-preview_eval_fanrs-2026-12-24-g490)).
Release builds before (`16481678`) and after the change, `engine-bench unseen` on a cloud machine of 4 cores (Intel Xeon at
2.3 GHz, 15 GB, Linux, nothing else running), 4 threads, cold, median of five, one build after the other on the same files. Seeds 512207 and
738451 were drawn for this lot; 330565 and 660947 are those of the gap.

| Models (52 queries each line) | Rows | All queries, s | One in ten over, ms | At least twice as fast | By how much (median) |
|---|---:|---:|---:|---:|---:|
| `survey`, 512207 and 738451 | 1 M | 2.36 → 1.45 | 137 → 90 | 12 | ×4.1 |
| `zones` | 1 M | 0.71 → 0.48 | 29 → 16 | 11 | ×6.4 |
| `calls` | 1 M | 0.39 → 0.30 | 25 → 19 | 2 | ×15 |
| `survey` | 10 M | 14.9 → 12.9 | 722 → 525 | 10 | ×4.2 |
| `zones` | 10 M | 4.34 → 3.12 | 126 → 45 | 12 | ×6.8 |
| `calls` | 10 M | 2.86 → 1.75 | 34 → 24 | 7 | ×2.7 |
| `survey`, 330565 and 660947 (keys far apart) | 1 M | 32.1 → 1.67 | 2,610 → 65 | 23 | ×29 |
| `zones` | 1 M | 1.75 → 1.33 | 79 → 49 | 10 | ×6.1 |
| `calls` | 1 M | 1.31 → 1.27 | 31 → 24 | 2 | ×11 |

Much of the gain on `survey` of the last two seeds is cause 15: the first query through the panels unpacks the codes of
keys far apart, and the queries after it no longer make a table of their whole range.

| Query, cold, ms | 1 M: before | After | 10 M: before | After |
|---|---:|---:|---:|---:|
| `survey 18` (738451), a ratio by panel and theme | 141 | 11 | 722 | 133 |
| `survey 16` (738451), a sum by panel, all towns but two | 86 | 14 | 410 | 62 |
| `survey 07` (512207), a matrix by age and panel with its totals | 138 | 41 | 809 | 224 |
| `zones 07` (512207), by office, year, line and seller | 29 | 7 | 230 | 26 |
| `zones 20` (738451), the sellers' ranks | 29 | 0.7 | 87 | 2.1 |
| `calls 01` (512207), cells reached by their calls, by tariff | 39 | 3 | 552 | 14 |
| `survey 13` (660947), by question, age and panel | 4,511 | 46 | – | – |
| `survey 03` (660947), a ratio by panel | 5,207 | 13 | – | – |
| `zones 26` (660947), by seller, month and line | 207 | 47 | – | – |
| `survey 25` (330565), by respondent, panel and question | refused | 166 | – | – |

- **The models without such a relationship** (`stock`, `claims`, `members`, the same seeds and sizes, 468 queries): the
  median gain is ×0.98 to ×1.21, one run each. Of the 936 queries of the six models, three looked slower by more than 20 %
  and 10 ms (`zones 02` and `claims 12` of 738451, `survey 26` of 512207, 10 M rows); asked again of the two
  builds in three turns or more, none was.
- **When one scan does not pay.** Bridges made for this, 1 M sales, a sum by panel: a million people in 10 panels of 20 drawn for each, nearly
  all with a set of their own, 656 → 647 ms (the choice keeps a scan for each panel; one scan took about 800 in a slower build);
  in 6 of 12, 269 → 58 ms; in 2 of 4, 61 → 34 ms. Finding out costs something: 200,000 such people with a sale each, by
  panel and month, 94 → 119 ms.
- **Warm.** `zones 07` at 10 M rows is asked again in 8.6 ms, 1.7 before: the first rows of a table list a column of the
  facts at each run, where the whole table was kept.
- **The answers** are the same but for the last digits of sums of doubles in eleven queries of `survey`: the same rows in
  the same order, 1.7·10⁻¹⁴ of the value at most ([G493](gaps-done.md#g493-the-last-bit-of-a-sum-of-doubles-depends-on-the-way-it-is-added-2026-12-24-closed-2026-12-24)).

### Percentiles, running totals and sums of doubles (2026-12-24)

G490, causes 9, 13 and 14 ([rows per value](storage-engine.md#rows-per-value-cratesscansrccountsrs-preview_eval_foundrs-2026-12-24-g490),
[running totals in one pass](storage-engine.md#running-totals-in-one-pass-preview_eval_sweeprs-2026-12-24-g490)). Two seeds
nobody had looked at, 701925 and 113828, the first two drawn. Both builds, the merged tree the work starts from (`97f9aa32`) and
this one, both with the release profile, open the same files, 4 threads, a cloud machine of 4 cores (15 GB, Linux), nothing
else running, medians of five runs; the build that goes first alternates by model. The fourteen models of each seed at
1 M rows; twelve models at 10 M: `stock`, `events`, `zones`, `ledger`, `meters`, `claims` of 701925, `sensors`,
`claims`, `staff`, `tasks`, `orders`, `calls` of 113828. Before → after, ms, median and slowest of each kind:

| Rows | Query | Queries | Cold, median | Cold, slowest | Warm, median | Median gain, cold |
|---|---|---:|---:|---:|---:|---:|
| 1 M | median and percentile | 18 | 112 → 5.9 | 3,475 → 53 | 0.4 → 0.4 | ×23 |
| 1 M | running total by day | 15 | 233 → 7.7 | 1,090 → 30 | 150 → 2.4 | ×19 |
| 1 M | standard deviation | 21 | 10.5 → 7.7 | 40 → 40 | 0.4 → 0.3 | ×1.2 |
| 1 M | rolling 28 days | 18 | 24.6 → 27.8 | 87 → 55 | 1.7 → 1.5 | ×1.0 |
| 10 M | median and percentile | 7 | 1,319 → 89 | 3,873 → 540 | 0.3 → 0.6 | ×12 |
| 10 M | running total by day | 8 | 164 → 10.9 | 795 → 63 | 165 → 2.5 | ×8.7 |
| 10 M | standard deviation | 10 | 82 → 72 | 513 → 391 | 0.5 → 0.3 | ×1.2 |
| 10 M | rolling 28 days | 9 | 31 → 25 | 85 → 70 | 1.6 → 1.6 | ×1.1 |

On the star, cold: median and percentile of the amount by year 299 → 31 ms at 1 M rows and 2,864 → 89 ms at 10 M; the
running total by day 85 → 3.3 ms and 129 → 9.3 ms; `STDEV.P` of the amount by region 33 → 18 ms and 230 → 51 ms.

- **Answers.** The 1,040 queries give the same text of an answer in both builds, to the last digit.
- **The other queries**, 656 at 1 M rows and 278 at 10 M: median gain ×0.99 and ×1.00. Past 20 % and 10 ms, 8 were
  slower and 16 faster at 1 M, 6 and 6 at 10 M. Seven of those slower, and five of a model that asks none of these questions
  (`members` of 989633, 26 queries, 1 M rows), were asked again alone, by turns of processes: the least times of both builds are
  within 12 % or 1 ms of each other. Their medians are not always (`members 08` 4 → 7 ms): the machine's own speed changes by
  half from one minute to the next.
- **Peak memory** of a session at 10 M rows: within 3 %, or less (`zones` 400 → 294 MB, `meters` 1,000 → 875).
- **What stays slow.** A percentile or a deviation of 10 M different doubles, 0.2 to 0.5 s: `meters 20`, `claims 07`, `claims 11`,
  `claims 14` (701925), `calls 08`.

The two forms of the rows per value, alone (`counts_micro`, 4 threads, ms, lists against a histogram): 100,000 rows, 12 groups
of 20,000 values 3.6 against 0.4; 1 M rows, 12 of 200,000 13 against 26; 10 M rows, 12 of 80,000 42 against 91, 1,000 of 200 38
against 18.

### Cards, sums of doubles and row expressions (2026-12-25)

G772 ([sums of doubles](storage-engine.md#sums-of-doubles-cratesscansrcexactrs-realsrs-2026-12-24-g772)). Two seeds drawn after the build was finished,
543839 and 807154, models `sensors`, `survey` and `meters` of `engine-bench unseen`, every question. The merged tree the work starts from (`fcb3a8b6`) and this one,
both with the release profile, open the same files and take turns; a cloud machine of 4 cores (Xeon at 2.1 GHz, 16 GB, Linux), nothing else running, no
answer kept, medians of five runs at 1 M rows and three at 10 M. Before → after, ms, median of the questions of a kind (and the slowest):

| Question | 1 M, 4 threads | 1 M, 1 thread | 10 M, 4 threads | 10 M, 1 thread |
|---|---:|---:|---:|---:|
| card: sum, average, rows (4) | 12.6 → 2.4 (25.8 → 2.4) | 13.5 → 4.6 (24.3 → 6.0) | 49 → 8.7 (100 → 11) | 75 → 26 (159 → 43) |
| standard deviation (4) | 5.1 → 4.0 (21.9 → 7.1) | 6.1 → 5.7 (45 → 13) | 19.6 → 17.4 (146 → 26) | 38 → 36 (406 → 81) |
| `SUMX` of an `IF` (4) | 22.8 → 8.7 (33.8 → 11) | 55 → 18 (87 → 24) | 156 → 57 (276 → 76) | 410 → 145 (708 → 204) |
| `SUMX` of a `FILTER` (4) | 15.2 → 6.5 (27.1 → 24.9) | 29 → 9.4 (54 → 49) | 38 → 30 (155 → 65) | 106 → 72 (358 → 211) |
| `SUMX` of a product (7) | 13.8 → 7.1 (285 → 270) | 32 → 16 (412 → 422) | 101 → 53 (791 → 568) | 230 → 159 (1,996 → 1,160) |
| ratio of two sums (4) | 15.2 → 5.8 (27.8 → 15.6) | 31 → 15 (46 → 22) | 79 → 28 (114 → 55) | 226 → 91 (354 → 124) |
| rank (3) | 5.6 → 2.3 (6.7 → 6.4) | 11.4 → 4.8 (12.1 → 10.5) | 38 → 11 (42 → 19) | 159 → 41 (214 → 55) |
| year to date (2) | 13.9 → 6.7 (19.8 → 6.8) | 31 → 9.8 (48 → 12) | 71 → 13 (136 → 19) | 64 → 27 (119 → 45) |

The gain is that of the columns of nearly all different decimals: a card over one, 84 → 4.0 ms at 10 M rows on 4 threads. Over a few thousand values it
is level.

- **Answers.** The same in both builds, to the ninth digit; the last one can differ, since a sum is now rounded once.
- **All 156 questions**: median gain ×1.04 to ×1.07; a quarter faster and more, 47 to 53 of them in each of the four settings; a fifth slower and more, one or two.
  Those: four columns making some 200,000 groups, 10.4 → 13.1 and 141 → 178 ms at 1 M rows on 4 threads; a card
  over a column of 6,790 values on one thread, 3.8 → 5.0 ms at 1 M rows and 38 → 43 at 10 M; a share of the total, 40 → 51 ms at 10 M on one thread.
- **Peak memory** of a session: 22 % less to 24 % more (968 → 1,197 MB at worst): a column of nearly all different numbers keeps 8 bytes a row
  once it has been added.
- **What stays slow**: `SUMX` grouped by a table reached through a bridge between two dimensions (0.3 to 0.6 s), each cell of which is computed on its own.

### Margins and running totals (2026-12-22)

The `bigdim` data (10 M sales, 2 M customers), release client, a build without and with each
change run in turn, 3 rounds, `dax.clear_cache` before every query, ranges over the rounds. A
Windows laptop shared with other builds (processor load 47–99 % at the start of the rounds). The
results were identical in every round. BIcraft's own numbers.

**Sums of products** (G234, [storage engine](storage-engine.md#sums-of-products-preview_eval_linearrs-2026-12-22-g234)):
`SUMX(Ventes, Ventes[Montant] - Ventes[Quantite] * RELATED(Produit[PrixCatalogue]))`.

| Query | Before | After |
|---|---:|---:|
| the margin alone (`ROW`) | 15.5–17.8 s | 47–54 ms |
| by month (`SUMMARIZECOLUMNS`) | 15.2–18.0 s | 29–35 ms |
| by month, one cell at a time (`ADDCOLUMNS`, `CALCULATE`) | 15.2–16.2 s | 20–23 ms |
| one product by category, already a grouped scan | 3–13 ms | 3–4 ms |

**Running totals by date** (G235, [storage engine](storage-engine.md#conditions-of-a-filter-preview_eval_oncers-2026-12-22-g235)):
`SUMMARIZECOLUMNS(Calendrier[Date], "c", CALCULATE([CA], …))` with each filter below, one cell per
date; processor load 13–55 % at the start of the rounds.

| Filter | Before | After |
|---|---:|---:|
| `FILTER(ALL(Calendrier[Date]), Calendrier[Date] <= MAX(Calendrier[Date]))` | 4.7–5.5 s | 203–230 ms |
| the same with `VAR d = MAX(Calendrier[Date])` outside the `FILTER` | 129–157 ms | 139–178 ms |
| `FILTER(ALL(Calendrier), Calendrier[Date] <= MAX(Calendrier[Date]))` | 11.0–11.7 s | 8.3–10.0 s |
| `FILTER(ALLSELECTED(Calendrier), Calendrier[Date] <= MAX(Calendrier[Date]))` | 11.2–11.5 s | 8.2–9.5 s |

**Running totals over the whole date table** (G235, [storage engine](storage-engine.md),
"Aggregations"): the filter on the date table's rows is now read as codes of its key, a grouping
column of a scan the cells share after the first 16, as a filter on one column is. The same
release client with the change off and on, 3 interleaved rounds, `dax.clear_cache` before every
query; processor load 25–45 % at the start of the runs. The results were identical in every round.

| Query | Before | After |
|---|---:|---:|
| sales by date, `FILTER(ALL(Calendrier), Calendrier[Date] <= MAX(Calendrier[Date]))` | 5.7–5.8 s | 144–184 ms |
| the same with `ALLSELECTED(Calendrier)` | 5.5–5.6 s | 119–164 ms |
| margin (sum of products, G234) by date, `ALL(Calendrier)` | 14.7–15.3 s | 367–418 ms |
| `DISTINCTCOUNT` of 2 M clients by month, `ALL(Calendrier)`: still one scan per cell | 442–583 ms | 484–533 ms |
| sales by product, `FILTER(ALL(Calendrier), Calendrier[Annee] = 2023)`: unchanged path | 57–65 ms | 58–67 ms |
| six such constant filters in one table: unchanged path | 194–200 ms | 198–216 ms |

### Distinct counts over periods (2026-12-22)

G237, on the `bigdim` file (10 M sales, 2 M customers), without aggregations: `[Nb clients]`
(`DISTINCTCOUNT` of the customer key) over a period for every row of a table. Release builds
without and with the change, three alternating rounds, results cleared before each run, other
builds running (processor load 40 to 91 % when a query's rounds started). The answers are the
same in every round. A run at higher load (48 to 99 %) gave 2.2 to 20.3 s before and 0.88 to
1.20 s after.

| Query | Before | After |
|---|---:|---:|
| Rolling 28 days, by day | 5.59 to 6.28 s | 0.81 to 0.88 s |
| Rolling 7 days, by day | 1.52 to 1.57 s | 0.61 to 0.66 s |
| Year to date, by month | 2.04 to 2.08 s | 0.57 to 0.59 s |

The union of a period's days counts with a bitmap of the column's codes from one id per 128
codes, and sorts the ids below. The threshold comes from one union timed alone, in and out of
that range (2 and 30 sorted lists, best of 9 runs), how many times as fast the bitmap is:

| Codes in the column | 1 id per code | 1 per 32 | 1 per 128 | 1 per 256 | 1 per 512 | 1 per 2,048 |
|---:|---:|---:|---:|---:|---:|---:|
| 200,000 | 17 to 36 | 12 | 4.3 to 5.4 | 2.7 to 2.9 | 1.5 to 1.6 | 0.5 to 0.6 |
| 2 M | 19 to 30 | 7.8 to 7.9 | 2.3 to 3.0 | 1.4 to 1.5 | 0.9 | 0.2 to 0.3 |
| 20 M | 20 to 39 | 7.8 to 10 | 1.9 to 3.0 | 1.3 to 1.5 | 0.7 to 0.8 | 0.1 to 0.2 |
| 100 M | 20 to 37 | 4.1 to 13 | 2.2 to 3.6 | 1.2 to 1.8 | 0.4 to 0.8 | 0.2 to 0.3 |

Keeping the bitmap from one period to the next gained little where the ids are many (the marking
is the cost there), so each union makes its own.

### Standard deviations and medians by group (2026-12-23)

G241 ([storage engine](storage-engine.md#requests-preview_eval_storagers)): the data and method of
[the margins below](#margins-over-doubles-and-divisions-2026-12-23) (10 M sales, Linux, 4 threads,
no build running, five runs in turns). The results were the same bits in every run.

| Query | Before | After |
|---|---:|---:|
| `STDEV.P(Ventes[Montant])` by store (200) | 5.7 s (5.4–5.9) | 0.30 s (0.25–0.32) |
| `VAR.S(Ventes[PrixU])`, doubles, by store | 4.9 s (4.7–5.0) | 0.20 s (0.19–0.24) |
| `MEDIAN(Ventes[Montant])` by store | 5.9 s (5.3–5.9) | 0.39 s (0.36–0.43) |
| `STDEV.S(Ventes[Montant])` by month (60) | 2.4 s (2.3–2.6) | 0.21 s (0.21–0.23) |
| `MEDIAN(Ventes[Montant])` by product (1,000) | 7.4 s (6.7–8.1) | 0.16 s (0.15–0.21) |

### Margins over doubles and divisions (2026-12-23)

G234 ([storage engine](storage-engine.md#row-expressions-by-blocks-preview_eval_blocksrs-2026-12-23-g234)):
10 M sales with a price and a discount in doubles (synthetic, one file), `dax.evaluate` timed at the
client of `bicraft-cli mcp`, optimized builds before and after run in turns, five runs each after one
not counted, `dax.clear_cache` before each. A shared Linux machine of 4 threads, no build running.
Medians, ranges in parentheses; the results were the same bits in every run.

| Row expression of a `SUMX(Ventes, …)` | Before | After |
|---|---:|---:|
| `Quantite * (PrixU - RELATED(CoutU))`, alone | 13.2 s (11.8–13.8) | 0.23 s (0.22–0.27) |
| the same by month (60 cells) | 15.4 s (15.1–16.2) | 0.26 s (0.25–0.27) |
| `DIVIDE(Montant - Quantite * RELATED(PrixCatalogue), Montant)` by month | 21.0 s (20.4–22.2) | 0.58 s (0.57–0.59) |
| `VAR c = Quantite * RELATED(CoutU) RETURN Montant - c` by category | 16.6 s (16.2–17.5) | 0.44 s (0.43–0.45) |
| `Montant * (1 - Remise)` by category | 5.0 s (4.5–5.6) | 0.34 s (0.34–0.43) |

### Conditions with variables, outer rows and `RELATED` (2026-12-23)

G235 ([storage engine](storage-engine.md#conditions-of-a-filter-preview_eval_oncers-2026-12-22-g235)):
the data and method of [the margins](#margins-over-doubles-and-divisions-2026-12-23) (10 M sales,
Linux, 4 threads, no build running, five runs in turns); each is the filter of a `CALCULATE([CA], …)`.
Same answers.

| Filter | Cells | Before | After |
|---|---|---:|---:|
| `FILTER(ALL(Calendrier), VAR m = MAX(Calendrier[Date]) RETURN Calendrier[Date] <= m)` | 1,826 days | 7.8 s (6.4–9.1) | 0.41 s (0.32–0.42) |
| the same over `ALL(Calendrier[Date])` | 1,826 days | 8.2 s (5.1–9.4) | 0.25 s (0.24–0.32) |
| `FILTER(ALL(Ventes), RELATED(Calendrier[Date]) <= MAX(Calendrier[Date]))` | 1,826 days | 4.0 s (3.0–4.3) | 0.51 s (0.46–0.62) |
| `FILTER(ALL(Calendrier), Calendrier[AnneeMois] <= 202100 + Produit[ProduitKey] / 2)`, an outer row | 1,000 products | 1.20 s (1.07–1.30) | 0.67 s (0.60–0.76) |
| `FILTER(ALL(Calendrier[Date]), Calendrier[Date] <= DATE(2021, 1, 1) + Produit[ProduitKey])` | 1,000 products | 0.58 s (0.53–0.88) | 0.23 s (0.22–0.25) |

### Running totals by `ISONORAFTER` (2026-12-23)

G363 ([storage engine](storage-engine.md#conditions-of-a-filter-preview_eval_oncers-2026-12-22-g235)):
`CALCULATE(SUM(F[Qty]), …)` by day over 2,000 days and fewer than 2,000 facts, so that the filter is nearly
all the work. Linux, 4 cores, the test profile, nothing else running, medians of five runs in turns with
`dax.clear_cache` before each. Same answers, but in the last row for the facts of no day: `>` and `<=` read
their blank date as 0, a sort order puts it first. The last column evaluates the condition row by row.

| Filter | `<=` | `ISONORAFTER` | Row by row |
|---|---:|---:|---:|
| `FILTER(ALL(D), …D[Key]…)` | 0.28 s | 0.35 s | 2.18 s |
| the same over `ALL(D[Key])` | 0.34 s | 0.34 s | — |
| the same over `ALLSELECTED(D[Key])` | 0.32 s | 0.34 s | — |
| `FILTER(ALL(D), …)` by month, then by day down | 0.38 s | 0.35 s | 2.53 s |

### Filters over the fact table (2026-12-23)

G239 ([storage engine](storage-engine.md#filters-over-the-fact-table-preview_eval_factrowsrs-2026-12-23-g239)),
10 M sales, `CALCULATE([CA], …)` with each filter below, alone or by month (60 cells). Release
builds before and after, in turns, three rounds, each the best of three runs with `dax.clear_cache`
before each; other sessions were building on the machine (processor 35–100 %). Same answers.

| Filter | Before | After |
|---|---:|---:|
| `FILTER(Ventes, Ventes[Montant] > 1000)`, alone | 0.46–0.48 s | 0.05–0.07 s |
| the same by month | 8.5–9.0 s | 0.04–0.06 s |
| `FILTER(ALL(Ventes), Ventes[Montant] > 1000)` by month | 28 s, or stopped at 30 s | 0.05–0.06 s |
| `… > 1000 && Ventes[Quantite] > 2` by month | 8.2 s (one round) | 0.03–0.07 s |
| `… > 1000 \|\| Ventes[Quantite] > 2` by month | 9.3 s (one round) | 0.58–0.90 s |

By month, a cell took some 75 ms in the scan and the hash of its filters, and 65 ms in the list of
rows and the mask of each table.

**The other conditions** (2026-12-23, second step): the data and method of
[the margins](#margins-over-doubles-and-divisions-2026-12-23) (Linux, 4 threads, no build running,
five runs in turns), by month (60 cells) but the second row (by year). Same answers.

| Filter | Before | After |
|---|---:|---:|
| `FILTER(Ventes, [CA] > 1000)`, a measure | stopped at 9 s | 0.36 s (0.33–0.39) |
| `FILTER(Ventes, CALCULATE(SUM(Ventes[Montant])) > 1000)` | not run | 0.33 s (0.31–0.38) |
| `… Quantite * Remise > MAX(Calendrier[MoisNum]) / 10`, 310 combinations | 11.1 s (10.6–11.7) | 0.06 s (0.06–0.06) |
| `… Montant * Quantite > MAX(Calendrier[MoisNum]) * 100`, millions of them | 18.5 s (one run) | 2.8 s (2.6–3.0) |
| `VAR f = FILTER(Ventes, Ventes[Montant] > 1000) RETURN CALCULATE([CA], f)` | 10.6 s (10.5–10.9) | 0.06 s (0.06–0.07) |
| `FILTER(Commande, Commande[Frais] > 10)`, 500,000 orders | 0.86 s (0.77–0.93) | 0.04 s (0.03–0.04) |
| `… Montant > 1000 \|\| Ventes[Quantite] > 2` | 0.91 s (0.87–1.00) | 0.21 s (0.20–0.23) |

### Composite measures and detail tables (2026-12-22)

G238, on the `bigdim` file (10 M sales, 2 M customers whose name is unique), one release client with
the change off and on, three alternating rounds of fresh processes. A Windows laptop shared with
other builds (processor load 2 to 39 % when a run started; the client ran at a low priority). Where
both give an answer it is the same. "Refused" is the message the visual showed. BIcraft's own
numbers.

**Measures made of several values, in a query** ([storage
engine](storage-engine.md#composite-measures-preview_eval_cellsrs-2026-12-22-g238)): evaluation time;
`PM` is `DIVIDE([CA], [Qte])`, `Evolution` this year's sales against last year's.

| Query | Before | After |
|---|---:|---:|
| by customer (2 M): sales, `PM`, a share, the 501 best | 19.8 s to over the 40 s allowed | 4.2–5.9 s |
| by customer: sales, last year's, `Evolution`, the 501 best | over the 40 s allowed | 1.1–3.1 s |
| by store and product (200,000 rows): sales, `PM` | 1.4–3.8 s | 0.5–1.6 s |
| by product and month (60,000 rows): sales, last year's, `Evolution` | 3.3–8.9 s | 0.28–0.65 s |

**On the canvas** (the first 1,000 rows of a table, a whole matrix), through `perf.refresh`:

| Visual | Before | After |
|---|---:|---:|
| table by customer: sales, `PM`, a share | refused | 3.8–12.0 s |
| table by customer: sales, `Evolution` | refused | 3.5–8.7 s |
| matrix by product and month: sales, `Evolution` | refused | 0.10–0.17 s |
| matrix by store and product: sales, `PM` (the row-by-row evaluator's in both) | 1.7–7.6 s | 1.8–3.4 s |
| date, customer, product ([first rows](storage-engine.md#first-rows-of-a-large-table-2026-12-22-g238)) | refused after 2.0–3.3 s | 6.1–10.8 s, then 3.1–7.1 s |
| date, customer, product, sales, quantity | refused after 2.2–5.1 s | 5.4–10.8 s, then 5.2–9.2 s |

A detail table's first window past those rows takes 3.5 to 10.3 s and holds 100,000 rows: the next
ones among them take 10 ms or less, one past them 4.2 to 16.2 s. The table by customer holds more
than the memory kept for windows, so each of its windows is evaluated again (3.6 to 13.1 s). The
same detail table sorted by its sales is refused as before, and as its export is: it has more than
8,000,000 groups.

### Tables iterated in the cells (2026-12-23)

G238, G240, G235 and G233 ([storage
engine](storage-engine.md#tables-iterated-in-the-cells-preview_eval_overrs-2026-12-23-g238)): 2 M sales, 200,000
customers in 2,000 cities, 1,000 products, 50 stores, 1,827 days; a shared cloud machine of 4 threads
(Linux) with nothing else of ours running. Release builds of the commit before and after, without
link-time optimisation, three rounds in turns, `dax.clear_cache` before each query; medians (lowest and
highest). "Refused" is past a limit of 9 s. `[Price]` is `DIVIDE([Amt], [Units])`, `[Growth]` this
year's sales against last year's. Where both give an answer it is the same.

| Value | By | Before | After |
|---|---|---:|---:|
| `RANKX(ALLSELECTED(Cust[Name]), [Amt])` | customer | refused | 0.52 s (0.52–0.57) |
| `RANKX(ALLSELECTED(Prod[Name]), [Price])` | product, year | refused | 0.01 s |
| the same | product | 4.9 s (4.7–4.9) | 0.01 s |
| `RANKX(ALL(Cust[Name]), [Price])` | customer | 1.36 s (1.30–1.42) | 0.32 s (0.32–0.33) |
| `AVERAGEX(VALUES(Store[Name]), [Price])` | product, year | 1.72 s (1.45–1.72) | 0.14 s (0.12–0.16) |
| `AVERAGEX(VALUES(Cust[Name]), [Price])` | year | 6.2 s (6.0–6.3) | 0.25 s (0.22–0.28) |
| `AVERAGEX(VALUES(Cust[Id]), [Price])` | city | refused | 0.67 s (0.63–0.68) |
| `MAXX(VALUES(Cal[Ym]), [Growth])` | product | 2.7 s (2.6–2.9) | 0.27 s (0.22–0.28) |
| `COUNTROWS(FILTER(VALUES(Cal[Ym]), [Growth] > 0))` | product | 2.7 s (2.5–3.0) | 0.25 s (0.23–0.25) |
| `SUMX(TOPN(10, VALUES(Prod[Name]), [Price]), [Amt])` | month | 0.33 s (0.32–0.41) | 0.04 s (0.03–0.04) |
| `ADDCOLUMNS(VALUES(Cust[Name]), "p", [Price])` | – | 1.26 s (1.19–1.44) | 0.22 s (0.18–0.24) |
| `TOPN(20, …)` of it | – | 1.19 s (1.06–1.26) | 0.15 s (0.13–0.17) |
| `SELECTEDVALUE(Cust[City])` | customer | refused | 0.24 s (0.23–0.32) |
| a running total whose condition is `VAR d = Cal[Date] VAR m = MAX(Cal[Date]) RETURN d <= m` | day | 6.3 s (5.3–6.7) | 0.20 s (0.15–0.20) |
| one from `CALCULATE(MIN(Cal[Date]), ALLSELECTED(Cal))` on | day | refused | 0.21 s (0.18–0.25) |

`MIN` and `MAX` of a text of 1 M distinct values by group, for one month of 60, the column loaded and not
ranked yet (two new processes of each in turns, a build running beside): by product 1.53–1.72 → 0.19–0.22 s, by
customer 1.88–1.93 → 0.43–0.50 s.

Level, as expected: a running total over `ALLSELECTED(Cal[Date])` (0.18 → 0.17 s), `RANKX` over a `FILTER`
evaluated for each product (0.43 → 0.36 s, ranges overlapping), `MIN` of a text of 1 M values by product
without a filter (0.79 → 0.83 s: the column is ranked, once).

### Conditions made of measures, functions by blocks and running distinct counts (2026-12-23)

G239, G234, G235, G240 and G233
([storage engine](storage-engine.md#filters-over-the-fact-table-preview_eval_factrowsrs-2026-12-23-g239)):
2 M sales, 200,000 customers in 2,000 cities, 1,000 products, 50 stores, 1,827 days, the price and
the discount of a sale in doubles (synthetic); a cloud machine of 4 threads (Linux) with nothing
else of ours running. Release builds of the branch before and after, without link-time optimisation,
three rounds in turns, `dax.clear_cache` before each query; medians (lowest and highest). "Refused"
is past a limit of 9 s, tried once. `[Amt]` is `SUM(Sales[Amount])`, `[Lines]` the count of sales,
`[Buyers]` the distinct count of customers, `[Avgp]` amount over quantity, `[Ly]` last year's
`[Amt]`. Where both give an answer it is the same.

| Value | By | Before | After |
|---|---|---:|---:|
| `CALCULATE([Amt], FILTER(Sales, CALCULATE([Amt], ALLEXCEPT(Sales, Sales[Cust])) > 60000))` | month | refused | 0.28 s (0.26–0.32) |
| `CALCULATE([Amt], FILTER(Sales, CALCULATE([Amt], ALLEXCEPT(Sales, Sales[Cust], Sales[Store])) > 3000))` | month | refused | 0.69 s (0.65–0.71) |
| `CALCULATE([Amt], FILTER(Sales, VAR a = [Amt] RETURN a > 1000))` | month | refused | 0.15 s (0.15–0.17) |
| `CALCULATE([Amt], FILTER(Sales, CALCULATE(SUMX(Sales, Sales[Qty] * Sales[Price])) > 1000))` | month | refused | 0.12 s (0.11–0.12) |
| `CALCULATE([Amt], FILTER(Sales, Sales[Amount] > AVERAGE(Sales[Amount])))` | month | 0.64 s (0.62–0.71) | 0.03 s (0.03–0.04) |
| `CALCULATE([Amt], FILTER(Sales, Sales[Amount] > AVERAGE(Sales[Amount])))` | day | refused | 0.03 s |
| `VAR a = [Avgp] RETURN CALCULATE([Amt], FILTER(Sales, Sales[Amount] / Sales[Qty] > a))` | month | 2.75 s (2.57–2.79) | 0.06 s (0.05–0.06) |
| `VAR a = [Ly] RETURN CALCULATE([Lines], FILTER(Sales, Sales[Amount] * 500 > a))` | day | refused | 0.05 s (0.04–0.06) |
| `VAR a = [Avgp] RETURN COUNTROWS(FILTER(Sales, Sales[Amount] > 2 * a))` | day | 2.63 s (2.52–2.81) | 0.04 s (0.04–0.05) |
| `VAR a = AVERAGE(Sales[Price]) RETURN SUMX(FILTER(Sales, Sales[Price] > a), Sales[Qty] * Sales[Price])` | month | 2.12 s (2.00–2.23) | 0.14 s (0.13–0.15) |
| `CALCULATE([Amt], FILTER(Sales, Sales[Amount] * Sales[Qty] > MAX(Cal[Month]) * 100))` | month | 0.69 s (0.61–0.72) | 0.04 s |
| `SUMX(Sales, MOD(Sales[Cust], Sales[Qty]) * Sales[Price])` | month | 1.82 s (1.80–1.85) | 0.07 s |
| `SUMX(Sales, DATEDIFF(Sales[Date], Sales[Ship], DAY) * Sales[Amount])` | month | 1.61 s (1.54–1.69) | 0.07 s |
| `SUMX(Sales, SQRT(Sales[Amount] * Sales[Qty]))` | month | 1.99 s (1.89–2.26) | 0.20 s (0.18–0.20) |
| `SUMX(Sales, SQRT(Sales[Amount] * Sales[Qty]))` | product | refused | 0.07 s |
| `SUMX(Sales, IF(SWITCH(TRUE(), Sales[Amount] * Sales[Qty] > 5000, "A", Sales[Price] > 100, "B", "C") = "A", Sales[Amount], 0))` | month | 2.88 s (2.68–3.24) | 0.15 s (0.14–0.15) |
| `MAXX(Sales, Sales[Cust] & "-" & Sales[Prod])` | month | 2.41 s (2.35–2.93) | 0.55 s (0.51–0.58) |
| `CALCULATE(SUMX(Sales, Sales[Qty] * Sales[Price] * (1 - Sales[Discount])), DATESYTD(Cal[Date]))` | month | 1.02 s (0.96–1.05) | 0.68 s (0.65–0.68) |
| `SUMX(VALUES(Cust[Id]), CALCULATE([Amt], KEEPFILTERS(Sales[Qty] > 2)))` | year | 7.56 s (7.30–7.73) | 0.11 s (0.11–0.12) |
| `SUMX(VALUES(Cust[Id]), CALCULATE([Amt], Sales[Qty] > 5 \|\| Sales[Discount] > 0.1))` | year | refused | 0.51 s (0.49–0.55) |
| `SUMX(VALUES(Cust[Id]), CALCULATE([Amt], SAMEPERIODLASTYEAR(Cal[Date])))` | year | refused | 0.19 s (0.17–0.19) |
| `SUMX(VALUES(Cust[Id]), CALCULATE([Amt], Sales[Store] IN {1, 2, 3}))` | – | 6.74 s (6.62–6.88) | 0.03 s (0.02–0.03) |
| `SUMX(VALUES(Cust[Id]), CALCULATE([Amt], FILTER(Sales, Sales[Qty] > 2)))` | year | 8.04 s (7.58–8.29) | 0.06 s (0.05–0.06) |
| `CALCULATE([Buyers], FILTER(ALL(Cal[Date]), Cal[Date] <= MAX(Cal[Date])))` | day | 2.49 s (2.24–2.50) | 0.17 s (0.16–0.20) |
| `CALCULATE(MEDIAN(Sales[Amount]), FILTER(ALL(Cal[Date]), Cal[Date] <= MAX(Cal[Date])))` | day | refused | 0.22 s (0.18–0.22) |
| `CALCULATE([Buyers], DATESYTD(Cal[Date]))` | day | 0.61 s (0.54–0.64) | 0.13 s (0.12–0.14) |
| `COUNTROWS(SUMMARIZE(Sales, Sales[Cust], "x", SUM(Sales[Amount])))` | – | refused | 0.38 s (0.36–0.42) |
| `COUNTROWS(SUMMARIZE(ADDCOLUMNS(Sales, "x", Sales[Qty] * 2), Sales[Cust], [x]))` | – | 4.98 s (4.68–5.00) | 1.59 s (1.58–1.72) |

Over 10 M sales and 2 M customers, a limit of 30 s, before once, after three times:

| Value | By | Before | After |
|---|---|---:|---:|
| `CALCULATE([Amt], FILTER(Sales, CALCULATE([Amt], ALLEXCEPT(Sales, Sales[Cust], Sales[Store])) > 3000))` | month | refused | refused |
| `CALCULATE([Amt], FILTER(Sales, VAR a = [Amt] RETURN a > 1000))` | month | refused | 0.46 s (0.43–0.46) |
| `CALCULATE([Amt], FILTER(Sales, CALCULATE(SUMX(Sales, Sales[Qty] * Sales[Price])) > 1000))` | month | refused | 0.47 s (0.45–0.50) |
| `CALCULATE([Amt], FILTER(Sales, Sales[Amount] * Sales[Qty] > MAX(Cal[Month]) * 100))` | month | 2.40 s | 0.14 s (0.14–0.16) |
| `SUMX(Sales, MOD(Sales[Cust], Sales[Qty]) * Sales[Price])` | month | 10.0 s | 0.36 s (0.35–0.37) |
| `SUMX(Sales, DATEDIFF(Sales[Date], Sales[Ship], DAY) * Sales[Amount])` | month | 8.51 s | 0.32 s (0.32–0.33) |
| `SUMX(Sales, SQRT(Sales[Amount] * Sales[Qty]))` | month | 7.23 s | 1.13 s (1.12–1.16) |
| `SUMX(VALUES(Cust[Id]), CALCULATE([Amt], Sales[Qty] > 5 \|\| Sales[Discount] > 0.1))` | year | refused | 7.03 s (6.89–7.79) |
| `SUMX(VALUES(Cust[Id]), CALCULATE([Amt], Sales[Store] IN {1, 2, 3}))` | – | refused | 0.20 s (0.20–0.21) |
| `CALCULATE([Buyers], FILTER(ALL(Cal[Date]), Cal[Date] <= MAX(Cal[Date])))` | day | 10.00 s | 0.83 s (0.82–0.87) |
| `CALCULATE([Amt], FILTER(Sales, Sales[Amount] > AVERAGE(Sales[Amount])))` | month | 1.61 s | 0.11 s (0.11–0.12) |
| `VAR a = [Avgp] RETURN CALCULATE([Amt], FILTER(Sales, Sales[Amount] / Sales[Qty] > a))` | month | 12.5 s | 0.23 s (0.21–0.27) |

**Left as they are**, the gain being under two: a measure of the row beside a value of the cell
(`FILTER(Sales, [Amt] > 5 * SELECTEDVALUE(Prod[Cost]))` by month: 0.74 s → 0.76 s), a filter that
reads the customer (`FILTER(ALL(Sales[Qty]), Sales[Qty] > MOD(Cust[Id], 5))` for each: 1.32 s → 1.29
s), a running `STDEV.P` by day (8.17 s → 7.14 s), running distinct counts of a column of 1,000
values (0.10 s → 0.11 s), `MIN` of a text of 200,000 values by city (0.11 s → 0.10 s).

The queries of a series share what `dax.clear_cache` keeps (relationship indexes, the columns read): asked
first in a new process, a condition on a measure of the row takes 0.34 s instead of 0.15 s, and
`KEEPFILTERS` for each customer 0.21 s instead of 0.11 s.

Timed alone (five runs, twice in turns),
`ADDCOLUMNS(SUMMARIZE(Sales, Sales[Cust], Cal[Year]), "x", [Amt])` is level (1.32 s for 865,245
groups), and a shape already fast by another path takes 5 ms more:
`SUMX(FILTER(Sales, Sales[Qty] > a), Sales[Amount])` by product, `a` the product's average quantity,
0.012 s → 0.017 s.

### Filters, running totals and rankings (2026-12-23)

The 22 queries on the machine of 4 threads (AMD Ryzen 3 3200U, Linux) with nothing else running:
release builds of the commit before branch `perf/filtered-running-rank` and of the branch, without
aggregations, two sessions of each in an order drawn for every query, the caches emptied before
each run (*cold* above). 318 runs of each at 1 M rows, 106 at 10 M; every answer is the same. Medians,
in ms:

| Query | 1 M before → after | 10 M before → after | What changed ([storage-engine.md](storage-engine.md)) |
|---|---:|---:|---|
| Q10, running total by month | 5.36 → 2.68 (×2.0) | 55.0 → 19.5 (×2.8) | the sum by month is read from the kept sum by date; a filter on the grouping's column is part of its lookup |
| Q13, rank of 1,000 products | 8.04 → 3.77 (×2.1) | 25.0 → 15.2 (×1.6) | the ranking is computed over all the cells at once |
| Q15, sum under a filter on the fact | 2.37 → 1.84 (×1.3) | 17.3 → 12.2 (×1.4) | a filtered total adds in registers, a range of ids is a comparison |
| Q09, two filters, sums by region | 4.41 → 3.33 (×1.3) | 65.5 → 45.3 (×1.4) | where few rows are left, only those are read |
| Q11, last year's value by month | 4.82 → 3.13 (×1.5) | 37.8 → 16.0 (×2.4) | as Q10 |
| Q03, Q04, Q08, Q12, Q14, Q16, Q19, Q20 | ×1.1–1.2 | ×1.1–1.6 | the kernel's loops are functions of their own |

- **The others** (Q01, Q02, Q05–Q07, Q18, Q21, Q22) are level or up to a tenth faster. Q17, the
  table by customer, was 9 to 11 % slower by its median in that run; with new processes, 12 times,
  either build came first and the medians of one build went from 15 to 28 ms at 1 M rows.
- **On Windows** (the machine above, shared with other builds) the processor cycles of each query
  at 1 M rows on one thread, median of 102 runs: Q10 ×0.48, Q13 ×0.51, Q11 ×0.64, Q15 ×0.79, Q04
  ×0.89, Q09 ×0.90, the others ×0.91–1.02.

### The slowest queries, and data unlike the bench's (2026-12-24)

G31 and G234 ([storage engine](storage-engine.md#distinct-counts-cratesscansrcdistinctrs-2026-12-23)). The 22
queries, the two variants (10 M sales each) and four synthetic data sets made to differ from the sales star,
115 queries in all:

- **orders**: 8 M lines in no order, every number a decimal, an article → family → sector snowflake, two
  relationships to the dates, 2 % of the article keys missing from the articles and 1 % blank;
- **ledger**: 6 M entries sorted by entity and date, text keys, document numbers of 19 digits, amounts of four
  decimals over many orders of magnitude, a fifth of the cost centres blank;
- **meters**: 5 M readings in one table of 26 columns, 300,000 devices, measured decimals and blanks;
- **patients**: 7 M acts of 1.5 M patients whose keys have gaps and come in no order.

Release builds before and after, in turns, `dax.clear_cache` before each run, medians of five, without
aggregations; a shared cloud machine of 4 threads (Linux) whose speed changed by up to two between hours,
nothing else of ours running. Every answer is the same. In ms:

| Data | Query | 4 threads | 1 thread |
|---|---|---:|---:|
| star | distinct customers by region | 32.5 → 17.1 (×1.9) | 99 → 49 (×2.0) |
| star | customers active in a year | 23.9 → 10.8 (×2.2) | 80 → 34 (×2.3) |
| star | sales by region, two slicers | 21.3 → 15.6 (×1.4) | 85 → 62 (×1.4) |
| 2 M customers | sales and distinct customers by country | 223 → 85 (×2.6) | 306 → 227 (×1.4) |
| 2 M customers | sales by segment, a range of customer keys | 171 → 100 (×1.7) | 291 → 190 (×1.5) |
| skewed | sales and distinct orders by customer, the 501 best | 528 → 301 (×1.8) | 926 → 454 (×2.0) |
| orders | `SUMX(Lines, Lines[Qty] * RELATED(Item[Weight]))` by sector | 1,328 → 377 (×3.5) | 1,392 → 519 (×2.7) |
| orders | distinct orders by article, the 501 best | 590 → 105 (×5.6) | 607 → 347 (×1.8) |
| orders | one order, by colour | 274 → 78 (×3.5) | 260 → 127 (×2.0) |
| orders | distinct orders and sales of one colour and month | 71 → 26 (×2.7) | 230 → 68 (×3.4) |
| ledger | entries and distinct documents without a cost centre | 380 → 72 (×5.3) | 421 → 120 (×3.5) |
| ledger | distinct documents and balance by account | 338 → 107 (×3.2) | 610 → 243 (×2.5) |
| meters | distinct codes by batch, the 501 best | 282 → 49 (×5.8) | 284 → 116 (×2.5) |
| meters | one device, by status | 6.5 → 3.2 (×2.0) | 11.9 → 4.2 (×2.9) |
| patients | distinct patients by town, the 101 best | 270 → 40 (×6.8) | 508 → 85 (×6.0) |
| patients | distinct patients of a year by blood group | 54 → 17 (×3.2) | 78 → 36 (×2.2) |
| patients | a range of patient keys | 98 → 44 (×2.2) | 166 → 103 (×1.6) |

- **What they shared**: tables with an entry per value of a large column made by one thread at each scan;
  the distinct values of many groups sorted by one thread, or marked by one when the groups were few and
  the values many; a test per row that the processor guesses wrong under a filter.
- **The others are level.** Where five runs differed by more than 5 % either way, 12 to 30 runs in turns with a
  second copy of the old build beside did not. Warm answers are level.
- **Peak memory** of a query in a new process, 4 threads: from a fifth less to 6 % more
  (`SUMX` by sector 366 → 295 MB, distinct customers by country 397 → 336, distinct documents by account 538 → 568).
- **Still slow**: sales by customer for one city, with the customer's segment (0.7 s: a group for every customer and
  segment), and what is refused past 5 s or 50 M combinations: a customer beside the customer's city and
  segment without a filter, a sum of decimals by hundreds of thousands of groups, columns of an article and
  of its sector together ([G31](gaps-done.md#g31-dax-evaluation-speed-on-large-models--fixed-for-the-bench-next-steps-open-closed-2027-01-01)).

### Edges of the fast paths (2026-12-24)

### What the speed lots made slower at 10 M rows (2026-12-24)

Branch `claude/regressions-at-10m` (G490). On seed 811478 at 10 M rows the four speed lots gained at the slow end and lost
on the usual query of four models. BIcraft's own times, release builds of `8af37979` (before the lots), of
`lead-merge-1224b` at `c6eace50` (after them, with two gains given back since the first figures) and of this branch, on
the same files; a cloud machine of 4 cores (Linux, 15 GB), nothing else running, the builds in turns query by query, five
rounds (three for "after the lots" on `events` and `members`), 4 threads, the queries every build answers:

| 10 M rows | Median cold, ms: before → after the lots → now | Median warm, ms | One in ten over, cold, ms |
|---|---:|---:|---:|
| `ledger` | 31.9 → 30.5 → 27.5 | 0.9 → 1.1 → 0.9 | 234 → 163 → 145 |
| `orders` | 15.8 → 18.8 → 13.5 | 0.6 → 3.4 → 0.6 | 333 → 204 → 199 |
| `events` | 37.8 → 43.8 → 33.4 | 1.8 → 17.0 → 0.8 | 910 → 792 → 216 |
| `members` | 6.7 → 66.3 → 6.5 | 0.6 → 5.9 → 0.6 | 635 → 322 → 366 |

No query of the four is slower than before the lots by more than 10 % and 3 ms, once those that seemed so were run again 9
to 21 times. What was slow, each found in the query detail and checked by undoing the one change:

- **Every request added up the texts in memory.** The memory budget asks what each column takes; the texts written out
  of a column were added up one by one each time: 95 ms of every answer of `members`, warm ones too, once a query had read
  its 10 M names, 15 ms on `events`, 2 to 5 on `orders`. This is the whole of the loss of the medians. The size is
  now added up once.
- **Short lists were made again.** A table of columns without a measure (`ledger 11`, `events 09`) read 10 M rows again
  for its 700 combinations at each run: warm 1.7 → 12.7 ms, now 1.4. Lists were kept from 4,096 combinations on; now also
  when they took 65,536 rows or more.
- **Distinct counts by few groups** (`ledger 24`, bitmaps of 4 MB): 15.8 → 28.7 → 14.9 ms. Workers held bitmaps of their own up to 2 MiB whatever the rows. Timed at 1, 3 and 10 M rows, own bitmaps cost
  less than parts up to half a byte a row (0.5 MB at 1 M rows, 5 MB at 10 M), so the limit follows the rows a filter
  keeps, 5 MiB at most.
- **Averages per member of the star** (1 M rows): month by customer makes 6.1 groups a row, which the lots number by the
  combinations held: a scan of 43 ms instead of 23 and a search for each pair, where the memory goes from 430 to
  190 MB. That stays; the members of each month, listed by a scan for each month, now come from one for all:

| The star, average per customer | 1 M rows, ms | 10 M rows, ms |
|---|---:|---:|
| by month | 145 → 166 → 143 | 1,996 → 1,344 (before → now) |
| by subcategory | 128 → 148 → 116 | 1,565 → 1,185 |
| by store | 304 → 228 → 131 | 4,944 → 1,296 |
| by region, per product | 16.1 → 11.8 → 4.8 | 94.8 → 18.4 |

**On another seed** (641903, looked at now: it judges nothing any more): `members`, `claims`, `calls`, `survey` and `ledger` at
1 M rows, `calls`, `ledger` and `claims` at 10 M, cold and warm, on 4 threads and on 1. Against the tree after the lots no
query is slower. Against the build before them it showed two more losses:

- **`TOPN` by texts** compared the texts of each pair of rows again: a matrix by long names with its totals (2,307 rows)
  took 57 ms before, 60 after the lots, now 17; warm 57 → 12. Each text's sort key is made once.
- **Left: numbers of many values, read again cold.** `SUMX(Answers, IF(Answers[Score] > 5, Answers[Weight], 0))` by theme takes
  103 ms instead of 73 on one thread, 47 instead of 41 on four. `Weight` has 747,107 different values, which stay in the file
  as it stores them since the lots (`docs/dev/beyond-ram.md`) and are decoded after each `dax.clear_cache`, 20 to 30 ms on one
  thread. It buys the memory they took. With a column of 11 values the two builds are level (5.7 and 5.9 ms).
- **Left, its cause not looked for**: at 10 M rows on one thread, two queries of `calls` take 39 → 45 ms (last value of the
  month) and 47 → 52 ms (largest first), 51 and 55 right after the lots; on four threads they are level.

Answers: 1,059 comparisons with the general evaluator at 4,000 rows and 876 at 100,000 (seed 641903, the fourteen
models), none wrong; 11 and 72 had no reference answer in the time allowed. Between the builds every answer timed is the same, but
one sum of doubles in its last digits (6.5e-14, `calls 03`).

### The speed lots on one tree (2026-12-24)

Branch `claude/merge-speed-again`: `claude/merge-speed-lots`, `claude/fast-path-edges` and
`claude/public-data-answers` merged on `lead-merge-1224b`. BIcraft's own times, Linux, 4 threads, 1 M rows, release,
cold (`dax.clear_cache` before each), medians of two to five runs, the builds one after the other on a machine with
nothing else running (but the two refusals of "Before", seen while it built). Data: the bench's sales star, and `claims`, `calls` and `members` of `engine-bench unseen`
(seed 1), each with its 24 queries. Every build that answers gives the same rows, to 11 digits.

| Query | Before | The best lot alone | Merged |
|---|---|---|---|
| Star: `SUMX(Ventes, IF([Montant] > 1000, [Quantite], 0))` by product | refused after 8 s | 23 ms | 23 ms |
| Star: customers by product, the 501 largest | refused | 78 ms | 78 ms |
| Star: combinations of customer and product counted by region | 467 ms | 28 ms | 10 ms |
| Star: `MOD` of a product by month | 924 ms (`public-data-answers` alone) | 24 ms | 24 ms |
| `claims`: `SUMX` of a `FILTER` | 329 ms | 18 ms | 18 ms |
| `claims`: average per member | 1,081 ms | 125 ms | 134 ms |
| `calls`: `SUMX` of a product past 2^53 by year | 341 ms | 163 ms | 116 ms |
| `calls`: distinct count by month | 13 ms | 4.6 ms | 4.4 ms |
| The 24 queries of `claims` / `calls` / `members`, in all | 1,699 / 1,049 / 1,175 ms | | 440 / 737 / 1,197 ms |

- **Two gains the merge lost were given back**: the combinations counted (69 ms on the merged tree at first) and the
  product (434 ms), where a list of nearly one combination a row had taken the place of the rows.
- **Slower than before**: a sum of doubles by 1.3 M groups asked again after `dax.clear_cache` (`calls`, average per member:
  76 → 128 ms; 107 and 109 ms the first time). One state a group is kept, where there was one a group and 65,536
  rows, about 500 MB here: what lets larger groupings answer.
- `members` is level: a text searched in 1 M names (0.9 s) is most of it. A filter table over two tables (`TREATAS`) is
  refused as before.

**Whole-number keys far apart, corrected (G652; 2026-12-24).** Three models of seed 660947 unlike one another and `orders`, 1 M
rows, 4 threads, the builds before and after `claude/keys-far-apart` on a cloud machine of 4 cores and 16 GB. The 26
queries of each, median cold time of a query added up (`stock` and `events`: median of three runs in turns, nine
repetitions each):

| Model, its keys | Before | After | File | Peak memory, MB |
|---|---:|---:|---|---|
| `survey`, far apart | 28.6 s | 1.3 s | 14.9 → 14.0 MB | 1,260 → 210 |
| `stock`, dense | 187 ms (again: 177) | 193 ms | 6.7 MB, the same | 96 → 102 |
| `events`, dense | 1,237 ms (again: 1,300) | 1,242 ms | 54.2 MB, the same | 401 → 412 |
| `orders`, far apart | not loaded | loaded in 3 s | 33.5 MB | 454 |

Every answer is the same before and after. On the dense models the median gain is ×0.99, twice; the build
before measured against a copy of itself ("again") gives ×1.08 and ×0.96, so no difference is told from noise.

## Groups, ranks and first rows (2026-12-25)

G722 ([storage engine](storage-engine.md#first-rows-of-many-groups-preview_eval_topn_narrowrs-2026-12-24-g722)): the tree of
`lead-merge-1224b` before and after branch `claude/twice-as-fast-groups`. BIcraft's own numbers, measured: release builds, a Linux
cloud machine (4 virtual cores at 2.1 GHz, 16 GB) with nothing else running, no answer or scan kept, the two builds in turns.

**Three models drawn from two seeds** (`events`, `orders`, `staff`; 374443 and 398142, drawn after the build measured), on 4
threads and on 1: the time before divided by the time after, the median of the questions of a kind, the lowest and the highest.
Medians of five runs at 1 M rows, of three at 10 M. Differences under 10 % are noise on this machine.

| Question | 1 M rows | 10 M rows |
|---|---:|---:|
| table of columns of many values | ×2.38 (×0.89 to ×12.71) | ×1.84 (×0.88 to ×40.89) |
| by four columns | ×1.43 (×1.17 to ×2.23) | ×1.03 (×0.93 to ×1.34) |
| matrix with its totals | ×1.20 (×0.89 to ×1.51) | ×1.14 (×0.86 to ×1.60) |
| by two columns | ×1.06 (×0.98 to ×1.26) | ×1.06 (×0.93 to ×1.35) |
| by three columns | ×1.05 (×0.83 to ×1.50) | ×1.03 (×0.84 to ×1.27) |
| by one column | ×1.02 (×0.96 to ×1.09) | ×1.04 (×0.97 to ×1.17) |
| rank | ×1.03 (×1.00 to ×1.38) | ×1.02 (×0.73 to ×1.13) |
| running total | ×1.02 (×0.94 to ×1.25) | ×1.03 (×1.01 to ×1.15) |
| top 10 filter | ×1.02 (×0.94 to ×1.18) | ×1.03 (×0.95 to ×1.19) |
| ratio of two sums | ×1.01 (×0.88 to ×1.07) | ×1.05 (×0.96 to ×1.32) |
| table by many values, largest first | ×1.06 (×0.96 to ×1.23) | ×0.99 (×0.94 to ×1.09) |
| filter on a measure | ×0.99 (×0.84 to ×1.05) | ×1.03 (×0.98 to ×1.23) |
| rolling 28 days | ×0.99 (×0.93 to ×1.25) | ×1.00 (×0.95 to ×1.07) |
| year to date | ×1.00 (×0.93 to ×1.02) | ×0.97 (×0.93 to ×1.11) |
| share of the total | ×0.96 (×0.81 to ×1.10) | ×0.95 (×0.75 to ×1.08) |

The first 502 rows of a table over a customer and a second column, 10 M rows, 4 threads: 1,884 → 102 ms, and 2,408 → 185 ms with
other columns; a table over users, their country and their plan did not gain (698 → 699 ms). The other questions asked at
1 M rows are level: medians from ×0.98 to ×1.00. A question slower by more than 10 % on 4 threads was not on one thread, nor the other
way round.

**The sales star**, in ms, medians of 40 runs at 1 M rows and 15 at 10 M:

| Query | 1 M, 4 threads | 1 M, 1 thread | 10 M, 4 threads | 10 M, 1 thread |
|---|---:|---:|---:|---:|
| Q03 | 1.1 → 1.2 | 1.8 → 1.7 | 6.0 → 5.8 | 20 → 20 |
| Q04 | 1.7 → 1.7 | 3.2 → 3.2 | 8.9 → 8.9 | 31 → 29 |
| Q05 | 4.1 → 3.3 | 7.3 → 5.8 | 12 → 10 | 38 → 35 |
| Q10 | 2.0 → 2.0 | 3.5 → 3.5 | 7.2 → 7.1 | 21 → 22 |
| Q13 | 2.3 → 2.5 | 3.8 → 4.1 | 7.3 → 7.2 | 21 → 23 |
| Q14 | 1.2 → 1.1 | 2.3 → 2.1 | 6.2 → 6.2 | 20 → 19 |
| Q17 | 6.8 → 6.8 | 9.9 → 10 | 42 → 41 | 121 → 106 |
| Q21 | 2.3 → 2.1 | 5.1 → 5.0 | 13 → 12 | 41 → 39 |

Q05 (two joins, 2,000 groups) reads its keys through the loops that changed; the others are level.

**What the machine allows.** A small program with the same loops and nothing else, best of 15: memory is read at 8.6 GB/s by one thread
and 30 by four. For each row, a lookup and an addition take 0.99 ns when tables and sums are in the first cache, two lookups and an
addition 1.50 ns; an addition at a random place takes 1.1 ns in 128 KB of sums, 4.3 in 8 MB, 9.7 in 64 MB. So 10 M rows summed by
two keys cannot take less than 15 ms on one thread, before the columns are unpacked; the kernel alone takes 22.9 ms, unpacking included
(28.7 before), and 6.3 ms on four threads (8.2 before). By three keys 52.5 → 33.1 ms on one thread, 14.1 → 10.1 on four; three
columns by three keys 84 → 49 and 18.7 → 14.5. A sum by one key did not change.

## Edges of the fast paths (2026-12-24)

G31, G233 and G234 ([storage engine](storage-engine.md#edges-of-the-fast-paths-2026-12-23)): queries that
differ by one thing, before and after branch `claude/fast-path-edges`. BIcraft's own numbers, measured: optimized
builds without and with the change (`BICRAFT_REAL_LIMITS`, no link-time optimization), 4 threads, a Linux cloud machine with nothing else
running, caches emptied before each run, medians of five (one run past 2 s), in ms. *Refused*: past the 50 million
combinations or 30 s. 1 M sales, 100,000 customers in 2,000 cities, 2,000 products in 12 families, 300 stores, in
three shapes: **5 years** of dates, **41 years**, and **mixed**: 41 years, 9,000 products, 5 % of blanks,
keys missing from the dimensions, amounts in doubles and quantities in decimals.

| Query | 5 years | 41 years | mixed |
|---|---:|---:|---:|
| a customer and the customer's city | refused → 26 | refused → 28 | refused → 26 |
| a customer and a month | 283 → 112 | refused → 123 | refused → 147 |
| a product and a date | 185 → 118 | refused → 116 | refused → 144 |
| a customer and a product | refused → 131 | refused → 117 | refused → 141 |
| the same, an average price | refused → 434 | refused → 436 | refused → 437 |
| the same, one city of 2,000 | 4,979 → 6.4 | 4,478 → 6.5 | refused → 7.3 |
| a customer, a date and a product | refused → 149 | refused → 138 | refused → 157 |
| five columns, one day | refused → 24 | refused → 19.6 | refused → 22 |
| a customer and a product, with the total | refused → 620 | refused → 661 | refused → 714 |
| a sum of doubles by customer | 51 → 14.9 | 49 → 15.0 | 34 → 15.2 |
| customers and products, no value | 1,096 → 170 | 970 → 161 | 954 → 179 |
| orders, customers and dates, no value | 1,085 → 141 | 1,150 → 129 | 1,098 → 139 |
| `ADDCOLUMNS(SUMMARIZE(…), "v", [Sum])`, first 501 | refused → 217 | refused → 234 | refused → 244 |
| sums by family, product and date, by family | 9,051 → 170 | refused → 228 | refused → 173 |
| `COUNTROWS(VALUES(Sales[CustomerKey]))` by month | 36 → 1.6 | 245 → 8.8 | 246 → 8.9 |
| `COUNTROWS(SUMMARIZE(Sales, Customer[City]))` by month | 2,394 → 5.4 | 3,273 → 22 | 3,164 → 24 |
| `CALCULATE([Sum], Sales[Amount] > 1000)` by 12 | 106 → 18.2 | 106 → 18.1 | 114 → 18.8 |
| `CALCULATE([Sum], Sales[Status] = … || Sales[Channel] = …)` | 870 → 7.5 | 850 → 7.3 | 924 → 8.8 |
| a running total by month | 25 → 6.2 | 601 → 150 | 4,608 → 156 |
| a running total by day | 91 → 78 | 22,488 → 4,443 | refused → 4,617 |
| a running total of doubles by month | 140 → 12.7 | 6,195 → 156 | 5,644 → 161 |
| year to date by day | 54 → 55 | 7,716 → 1,472 | refused → 1,489 |
| year to date of doubles by month | 5.8 → 5.9 | 2,780 → 84 | 2,257 → 82 |
| last year's buyers by month | 9.5 → 8.0 | 330 → 86 | 339 → 82 |
| `SUMX(Sales, Sales[Qty] * Sales[Price])`, doubles, by 12 | 525 → 35 | 547 → 35 | 552 → 35 |
| the same by customer | refused → 61 | refused → 62 | refused → 67 |
| `SUMX(Sales, IF(Sales[Status] = …, Sales[Amount], 0))` | 436 → 36 | 403 → 37 | 412 → 38 |
| `SUMX(FILTER(Sales, … && …), …)` by 12 | 87 → 2.8 | 86 → 2.8 | 105 → 26 |
| `SUMX(Sales, ROUND(…, 2))` by 12 | 542 → 44 | 572 → 44 | 566 → 45 |
| a margin by customer and product | refused → 481 | refused → 493 | refused → 425 |
| `COUNTROWS(FILTER(Sales, Sales[Amount] > 1000))` by month | 158 → 23 | 919 → 24 | 878 → 18.9 |

- **All of them.** 166 queries on each shape. Refused: 14, 19 and 29 before, 1 after (a filter over columns of two
  tables). Over the queries both builds answer, geometric means: 1.7, 1.8 and 2.2 times as fast cold, 1.2 to 1.3 warm.
- **Slower.** A query repeated without emptying the caches: customers with their city and no value, 7 → 13 ms
  (the whole table was kept, 45 ms the first time, 17 now); a running total over `ALLSELECTED` of 41 years,
  82 → 147 ms (578 → 151 the first time). Products ranked in each of 41 years, 57 → 66 ms, by the same requests
  and code. A condition compared with a value of each of 494 cells: 6.5 → 7.0 s alone, 4.4 → 6.9 s after
  other queries, which used to unpack its column. The others that read slower were run again by turns, three to five
  processes of each build: within 7 %, 1 ms at most.
- **Unseen models.** `cargo xtask engine-bench unseen` (seed 777123, 1 M rows, 24 queries on each of 13 models
  as different from the star as the seed draws them; the build of the fourteenth, `orders`, ran out of 14 GB of memory
  without the change too): 310 of the 312 answers are the same, one that was refused after 20 s answers in 3.4 s, and
  one sum of doubles, now added row after row, differs by 8 × 10^-15. Geometric means: 1.15 times as fast cold, 1.09
  warm; the largest gains 708 → 17 ms, 1,007 → 36 and 10,241 → 1,081. Slower by more than 5 % and 1 ms: two,
  10.3 → 12.9 and 31.5 → 34.7 ms, not run again. With 4,000 rows and four seeds, all fourteen models: 1,336 of 1,344
  answers the same, the other eight sums of doubles added row after row.
- **The bench's own queries** at 4 M rows, five processes of each build by turns: the 22 are level (geometric mean 1.02
  cold and warm, none slower by over 5 %), the 15 edge cases 1.2 times as fast, the 14 over 800,000 customers 1.08 (one
  read 24.3 → 26.8 ms).

### Conditions on texts, first rows, large dimensions (2026-12-24)

Causes 6, 10 and 19 of [G490](gaps-done.md#g490-the-engine-on-data-it-was-not-tuned-for-2026-12-23-closed-2027-01-01), before (the tree
`lead-merge-1224b`) and after, on a cloud machine of 4 cores and 16 GB, Linux, 4 threads. Both are release builds without
link-time optimisation. *Cold* empties the kept results before each run, *warm* does not.

**Asked for the lot**, over `members` of `engine-bench unseen`: a sum of the contributions by means of payment under a
filter on the members, in ms, cold / warm. At 1 M members, medians of three runs, two processes of each build in turns, the
lowest and highest over seeds 905317 and 118246:

| Filter, or table | Before | After |
|---|---:|---:|
| Name contains (`SEARCH(…) >= 1`) | 1,133–1,564 / 1,089–1,216 | 190–325 / 3 |
| Name starts with (`SEARCH(…) = 1`) | 790–863 / 766–891 | 46–66 / 3 |
| `CONTAINSSTRING` | 159–486 / 178–480 | 47–79 / 3–4 |
| `LEFT(name, 3) = …` | 130–454 / 116–548 | 46–63 / 3 |
| Name not blank | 288–309 / 276–292 | 16–24 / 3–4 |
| All names but two | 29–41 / 22–33 | 23–41 / 3 |
| A range of birth dates | 7.4–10.3 / 1.5–2.1 | 5.1–7.3 / 1.7–1.9 |
| The first 502 names, alone | 356–363 / 336–372 | 26–28 / 26–27 |
| The first 502 names with their sum | 48–114 / 17–86 | 45–116 / 11–16 |
| The same by means of payment | 51–122 / 19–91 | 46–55 / 11–18 |

At 10 M members (seed 905317): `SEARCH` 19,200 / 18,800 → 1,170 / 23 ms; all names but two 396–477 / 299 → 267–317 / 24; the birth dates
54 / 1.6 → 33 / 1.7. The first run of a process, which reads the columns from the file, takes as long as before (7 to 35 s).

**What the seeds draw** (`unseen run`, 24 to 26 queries a model, medians of three): no answer differs. Geometric mean of the gains, and
peak memory:

| Model | Seed, rows | Cold | Warm | Peak, MB |
|---|---|---:|---:|---:|
| `members` | 905317, 1 M | 1.03 | 1.08 | 394 → 395 |
| `events` | 905317, 1 M | 1.05 | 1.06 | 345 → 316 |
| `wide` | 905317, 1 M | 0.99 | 1.04 | 669 → 642 |
| `stock` | 905317, 1 M | 1.10 | 1.12 | 153 → 143 |
| `members` | 118246, 1 M | 0.97 | 0.98 | 287 → 301 |
| `events` | 118246, 1 M | 0.97 | 1.04 | 305 → 276 |
| `wide` | 118246, 1 M | 1.23 | 1.35 | 718 → 701 |
| `orders` | 118246, 1 M | 1.08 | 1.16 | 321 → 245 |
| `stock` | 118246, 1 M | 1.05 | 1.11 | 199 → 188 |
| `survey` | 118246, 1 M | 1.00 | 1.03 | 251 → 252 |
| `members` | 905317, 10 M | 1.30 | 1.20 | 2,961 → 2,951 |
| `stock` | 905317, 10 M | 1.02 | 1.06 | 512 → 503 |
| `events` | 118246, 10 M | 1.03 | 1.17 | 1,920 → 1,653 |
| `members` | 118246, 10 M | 0.92 | 1.07 | 1,881 → 1,997 |

- **Larger gains**: tables sorted by names, asked again (two facts by customer 166 → 16 ms, `wide` 318 → 95, `events` at 10 M rows
  331 → 65 and 398 → 178).
- **Models that ask for none of this.** `ledger` and `tasks` (905317, 1 M rows), two processes of each build in turns, nine runs a
  query: 0.96 and 0.97 cold, 0.99 and 0.97 warm, over queries of a few milliseconds; the two processes of one build
  differ by up to 5 %. Peak memory 177 → 181 and 136 → 141 MB. A running total that read 5.0 → 6.0 s there was level when asked alone by turns.
- **Slower once, not run again**: an average per member 137 → 173 ms, a deviation 20 → 26 ms (10 M rows), and the cold runs of
  `members` 118246 at 10 M rows, 8 % in all.
- **Memory** of the text searches at 1 M members: 405 → 447 MB on one seed, 358 → 282 on the other.

### From a file to the first answer (2026-12-23)

The same builds and machine: a new process for each query opens the 106 MB file of 10 M rows
(`file.open`) and answers once. 27 runs of each, best and median in ms, the same answers:

| Query | Before | After |
|---|---:|---:|
| Q15, sum under a filter on the fact | 336 / 344 | 247 / 261 (×1.3) |
| Q10, running total by month | 353 / 382 | 284 / 295 (×1.3) |
| Q13, rank of 1,000 products | 336 / 357 | 282 / 301 (×1.2) |
| Q09, two filters, sums by region | 436 / 457 | 426 / 451 (level) |

- **What changed.** `file.open` no longer decompresses the whole data model: a query decompresses the
  blocks of the columns it reads, 15 of 60 for Q15. The distinct ids of a column are found 1.0 to
  3.2 times faster, depending on how many there are.
- **Peak memory** after the first answer (median): 296 → 333 MB. The compressed part is held twice,
  which takes more than the decompressed backup did.
- **What was left** is G263, below.

### The first answer with the part left in the file (2026-12-23)

A new process opens the file of 10 M rows and answers once, before and after G263, on the shared machine of
4 threads above, the file in the system's cache: 15 runs of each, alternated, the same answers. Both are
release builds without link-time optimisation of a program that runs `file.open`, then `dax.evaluate`.
Medians [lowest–highest]:

| Query | Before | After | Peak memory |
|---|---:|---:|---:|
| Q15, sum under a filter on the fact | 152 ms [135–167] | 135 ms [123–148] | 309 → 117 MB |
| Q10, running total by month | 188 ms [181–198] | 175 ms [160–190] | 326 → 146 MB |
| Q13, rank of 1,000 products | 182 ms [166–219] | 168 ms [149–181] | 331 → 147 MB |
| Q09, two filters, sums by region | 293 ms [274–317] | 279 ms [269–292] | 367 → 188 MB |

Over 1 M rows (9 runs): Q15 51 → 46 ms, Q09 66 → 64 ms, peak memory 69 → 50 MB and 75 → 57 MB.

### From a file to the first answer, again (2026-12-24)

A new process opens the file and answers once, before (`lead-merge-1224b`) and after G776, a cloud machine of 4 processors
(Intel Xeon at 2.1 GHz, a disk of 2 GB/s, a shared host whose times move by 10 to 30 % from one hour to the next). The file is
out of the system's cache but where said. Release builds, by turns, the same answers; medians in ms, from `file.open` to the answer.

| 10 M rows (106 MB) | 4 threads, before → after | 1 thread | Peak memory, 4 threads |
|---|---:|---:|---:|
| Q03, sum by category | 256 → 169 | 528 → 367 | 147 → 140 MB |
| Q05, sum by store and category | 294 → 217 | 599 → 462 | 168 → 154 MB |
| Q06, distinct customers | 215 → 137 | 347 → 248 | 117 → 121 MB |
| Q10, running total by month | 274 → 173 | 493 → 362 | 147 → 141 MB |
| Q15, sum under a filter on the fact | 243 → 163 | 550 → 343 | 156 → 120 MB |
| Q17, top 501 customers | 317 → 223 | 657 → 490 | 177 → 176 MB |
| A page of eight visuals, opened and drawn, from the start of the process | 705 → 522 | 1306 → 960 | 258 → 244 MB |

- **1 M rows** (12 MB), 4 threads: 77 → 58, 94 → 74, 57 → 44, 77 → 62, 78 → 57 and 101 → 73 ms; the page 251 → 224. The peak is
  5 to 7 MB higher; the memory the process allocates was the same where it was looked at, the rest is the part of the program's own file the system maps.
- **In the system's cache**, 15 runs, whole process: Q15 217 → 126 ms, Q10 218 → 144, Q13 197 → 158, Q09 318 → 248.
- **Models nobody tuned for** (`engine-bench unseen`, seeds 617384 and 283951, drawn once the work was done; `sensors`, `orders`, `ledger`, the first ten
  questions of each, three runs): at 10 M rows 2.2, 1.4 and 2.8 times sooner on average on 4 threads, 1.7, 1.3 and 2.0 on one; at 1 M rows
  1.3 to 1.4 on 4 threads and 1.2 to 1.3 on one. Of 120 questions, two are slower: one answered from the metadata alone, which only waits for the
  file's check (217 → 257 ms at 10 M rows), one by 4 % on one thread.
- **What changed**: [storage-engine.md](storage-engine.md#only-the-blocks-a-query-reads-2026-12-23). Q15 read three columns and now reads its
  two. The figures of the queries are of a build one commit older than the page's and those in the cache; the
  two were level when run by turns (six queries, 1 and 4 threads: 0.96 to 1.11).

### DirectQuery on a real PostgreSQL and a real MariaDB (2026-12-23)

A synthetic star schema on loopback: 5,000,000 sales, 500 products, 100,000 customers and 1,096 days, in
PostgreSQL 16.16 (1 GB of shared buffers) and MariaDB 10.11.14 (a 1 GB buffer pool, its other settings
the defaults), on a machine of 4 cores (Intel Xeon at 2.1 GHz, Linux) with nothing else running.
Table visuals of one measure, the source read again each time, in ms: the median of five runs (lowest
to highest), one process each, the builds before and after G10's lot of that day in turns. Release
builds without link-time optimisation. `live_queries_sent` (`direct_query_live_tests.rs`) times them.
*Unit price* is `DIVIDE([Sales Amount], [Units])`, *last year* `CALCULATE([Sales Amount],
SAMEPERIODLASTYEAR(Calendar[Day]))`.

| Visual | PostgreSQL before → after | MariaDB before → after | Rows sent before → after |
|---|---:|---:|---:|
| Units by category and year | 3,835 (3,825–4,005) → 534 (480–583) | 67,835 → 5,519 (one run) | 549,033 → 1,515 groups |
| Units by customer | 2,369 (2,221–2,739) → 1,548 (1,427–1,609) | 45,843 → 3,036 (one run) | 100,000 groups |
| Units, total | 158 (146–177) → 155 (153–160) | 666 → 667 (one run) | 1 group |
| Unit price by category and year | 6,576 (6,239–8,071) → 565 (519–667) | 6,756 (6,490–6,934) → 6,104 (6,066–6,217) | 5,000,000 rows → 1,515 groups |
| Unit price by customer | 7,481 (6,954–8,155) → 2,476 (2,258–2,804) | 7,430 (7,167–7,603) → 4,004 (3,777–4,423) | 5,000,000 rows → 100,000 groups |
| Unit price, total | 6,273 (6,021–6,995) → 234 (227–296) | 6,464 (6,330–6,631) → 930 (910–949) | 5,000,000 rows → 1 group |
| Last year by category and year | 6,443 (5,837–7,179) → 783 (741–1,178) | 6,394 (6,353–7,719) → 6,699 (6,662–6,874) | 5,000,000 rows → 7,672 groups (MariaDB 6,576) |
| Last year, total | 6,134 (6,069–6,500) → 348 (327–458) | 6,356 (6,292–6,631) → 1,740 (1,718–2,410) | 5,000,000 rows → 1,096 groups |
| Last year by customer (refused: too many combinations) | 6,337 (6,047–7,165) → 6,446 (6,250–7,114) | 6,650 (6,412–6,921) → 7,089 (6,966–7,308) | 5,000,000 rows |

- **What it hides.** The rows cross loopback here; over a network the 5,000,000 rows cost more. With the
  default `max_rows` (1,000,000) every visual that reads them is refused.
- **On MariaDB** a join of every sale on a primary key takes about 4 s for each table and a grouping by a
  text 5 s more, so two dimensions joined cost what reading the rows does (G281).

### DirectQuery: measure filters, two facts and joins (2026-12-23)

The star schema above with 5,000,000 sales and a second fact of 1,000,000 returns, synthetic, on
loopback: PostgreSQL 16 (Ubuntu's settings) and MariaDB 10.11.14 (a 1 GB buffer pool), on a cloud machine
of 4 cores with nothing else running, about half as fast as the one above on MariaDB. Median of three
evaluations (lowest to highest), in ms, the source read again each time, the build of `next` then this
lot's; test builds (`opt-level = 1`), so BIcraft's own part is slower than in a release.
`live_visuals_timed` (`direct_query_live_tests.rs`) times them.

| Visual | PostgreSQL before → after | MariaDB before → after | Sales sent before → after |
|---|---:|---:|---:|
| Units by category and year | 3,090 (3,007–3,103) → 562 (472–565) | 14,172 (13,145–14,199) → 6,450 (5,902–7,419) | 1,515 groups |
| Units by country (100,000 customers) and year | 3,803 (3,465–4,146) → 862 (852–962) | 15,973 (15,547–16,079) → 9,948 (9,643–10,391) | 5,480 groups |
| Units and orders by year, over a date | 389 (330–414) → 273 (253–298) | 4,122 (4,027–4,130) → 4,497 (4,072–4,506) | 1,096 groups, the same statement |
| Units by customer key, above 1,400 | refused (too many combinations) → 696 (588–785) | refused → 5,919 (5,524–5,940) | 100,000 groups → 659 (MariaDB 1,596) |
| Units by year, the ten best customers | 3,739 (3,442–3,744) → 2,037 (1,963–2,352) | 5,500 (5,385–5,789) → 6,377 (6,363–6,490) | 5,000,000 rows → 36 groups and a query of 110 values (MariaDB: the rows) |
| Units and returned units by category | 2,913 (2,903–3,308) → 379 (343–408) | 5,305 (4,974–5,393) → 5,122 (4,470–5,257) | 5,000,000 rows → 505 groups |

- **The first two rows** also read the returns whole before, for the blank row of the products and the
  days: about 2.5 s here.
- **On MariaDB** the third row's difference is the machine's: its statement did not change. The ten best
  customers still read the rows (grouping 100,000 names there takes over a minute), after one more query
  that counts the names. The two facts are grouped, but over loopback grouping 5,000,000 sales takes the
  server as long as sending them. A joined
  table kept by the server as its own (a `LIMIT` in it) halves a join; see G281 in
  [gaps-done.md](gaps-done.md#g281-a-visual-over-several-joined-tables-is-slow-on-mariadb-2026-12-23-closed-2026-12-23)
  for the statements tried.

### Readers held to roles (2026-12-24)

G484 ([storage engine](storage-engine.md#rows-the-roles-keep-preview_eval_rlsrs-2026-12-24-g484)). Linux, 4 cores, 15 GB; the
optimised build without link-time optimisation. Before, each of these answered with an error past 2,000,000 rows.

**View as**, on three synthetic models in memory (`preview_eval_rls_large_tests.rs`, `BICRAFT_RLS_ROWS=30000000
BICRAFT_RLS_TIMES=1`; two runs, four of the log, two of its measure). "Rows" is finding what the role keeps; "first" and "again" are the model's 5 to 9 queries
together, with nothing kept and then again; "alone" is the same queries first and again on the model whose hidden rows
were taken out. Every answer is the same as there. "Held" is what the role's rows take.

| Model and role | Rows | First | Again | Alone, first | Alone, again | Held |
|---|---:|---:|---:|---:|---:|---:|
| 20 M sales, four regions of five, by the store | 18–20 ms | 0.53–0.61 s | 0.22–0.23 s | 0.33–0.35 s | 0.22–0.23 s | 143 MiB |
| the same, the reader's own region (`USERPRINCIPALNAME()`) | 18 ms | 0.31–0.32 s | 0.21–0.22 s | 0.24–0.25 s | 0.21–0.22 s | 42 MiB |
| the same, three conditions on the sales, `RELATED` and a list of stores | 146–149 ms | 0.44–0.52 s | 0.22 s | 0.30 s | 0.21–0.22 s | 101 MiB |
| 30 M lines of a log, `\|\|` over three columns | 363–376 ms | 0.98–1.01 s | 0.81–0.88 s | 0.86–0.90 s | 0.81–0.83 s | 74 MiB |
| the same, two columns compared, by blocks | 246–267 ms | 0.60–0.62 s | 0.49–0.51 s | 0.51–0.53 s | 0.47–0.49 s | 50 MiB |
| the same, a measure (`[Bytes] > 20000`) | 682–692 ms | 1.25 s | 1.05 s | 1.09–1.10 s | 1.03–1.04 s | 89 MiB |
| the same, one host of 200 (`USERPRINCIPALNAME()`) | 52–61 ms | 35–39 ms | 7–8 ms | 8–9 ms | 6 ms | 6 MiB |
| 15 M postings and 7.5 M balances, a person's accounts through a bridge filtering both ways | 22–27 ms | 26–28 ms | 1 ms | 4 ms | 1 ms | 10 MiB |

**Served**: `cargo xtask readers` ([Many readers](web-deployment.md#many-readers)) on 10,000,000 sales, 20 s a run, the generator on
the same machine. Of 20 readers, 6 are held to one region of eight and 4 to their own through
`USERPRINCIPALNAME()`. All 369 answers compared were those of a reader alone under the same roles.

| Readers | Steps | p50 | p95 | Longest | Peak memory | Server cores |
|---|---:|---:|---:|---:|---:|---:|
| 1, every row | 20 | 7 ms | 712–731 ms | 0.94–0.99 s | 725–841 MiB | 0.3 |
| 20, every row (`--no-roles`) | 382 | 7 ms | 446 ms | 1.1 s | 1,490 MiB | 0.9 |
| 20, ten of them held to roles (two runs) | 349–354 | 14–15 ms | 759–783 ms | 1.5–1.6 s | 2,069–2,378 MiB | 1.6 |

A filter the general evaluator takes row by row does not end in its 120 s on 10,000,000 rows: `[CA] > 100` and
`CALCULATE(COUNTROWS(Ventes)) = 1` did not, before they were read as a filter over a fact table.

Between the two last rows, the difference is the first look at each question: readers of other rows do not share answers. A lone reader has too few
steps for its percentiles to mean much.

### Engine changes, before and after (2026-10-24 to 2026-10-25)

Each change was measured as an A/B: the base build and the change, 3 interleaved rounds per tier
(base, change, base, …), median per query over the rounds, 22/22 identical in every round.

**Opening a large PBIX** (`feat/open` 7506c1a against `main` 629c7a0, quiet machine;
`docs/dev/storage-engine.md` "Opening a large PBIX"). The `DataModel` is decompressed once instead
of twice before the first answer, the stored part is read on parallel positional reads, XPress9
decodes on one thread per core, and a column's segments and first-seen ids are built in parallel.

| Rows | `file.open` before → after | Start median before → after |
|---|---:|---:|
| 1 M | 32 → 27 ms | 89 → 60 ms |
| 10 M | 142 → 65 ms | 277 → 113 ms |

Every query's start is faster: at 10 M 95–145 ms instead of 257–323 ms, Q17 (one row per
customer) 288 instead of 472 ms; at 1 M 51–87 ms instead of 78–110 ms. Peak memory is unchanged
(10 M: 0.57 GB, 0.61 GB before). Projected to 100 M: `file.open` ~1.26 → ~0.58 s, start ~1.96 →
~0.75 s (milestone 2 then measured 0.44 s and 0.61 s).

**Result path without copies** (`feat/results` against `main` 629c7a0, quiet machine). Q05 warm
(2,000 rows) spent most of its time copying and allocating around the result. Tool replies are now
written straight from the result (`ToolResult::response_line`, byte-identical to the old
serialization, golden-tested), result objects are moved instead of copied by `json!`, `ORDER BY`
keys that name a result column are read in place, and text order compares without allocating.
Inside the server, Q05 warm at 1 M went from ~5.0 ms (call 3.5 ms, reply line 1.1 ms, drop
0.4 ms) to ~3.1 ms (call 1.8 ms: `ORDER BY` 0.45 ms, rows 1.0 ms); the rest of the wall time is
the transfer and the client's parse of the ~430 KB line. Wall times, ms:

| Query | Tier | Cold before → after | Warm before → after |
|---|---|---:|---:|
| Q05 (2,000 rows) | 1 M | 14.0 → 6.8 | 12.9 → 5.0 |
| Q05 | 10 M | 16.8 → 10.1 | 12.0 → 4.9 |
| Q05 with aggregations | 1 M / 10 M | 11.4 → 4.9 / 10.3 → 5.1 | 11.6 → 4.2 / 10.5 → 4.3 |
| Q13 (1,000 rows) | 1 M | 11.8 → 8.8 | 4.3 → 2.1 |
| Q13 | 10 M | 15.4 → 11.4 | 4.6 → 2.5 |
| Q17 (501 rows) | 1 M | 20.5 → 25.4 ¹ | 9.8 → 9.1 |
| Q17 | 10 M | 154 → 157 | 86.1 → 84.4 |

¹ Noise: its three cold rounds were 25.4, 20.2 and 30.8 ms. Five more interleaved rounds at 1 M
gave Q17 cold medians of 23.6 (before) and 20.7 ms (after). Q17 is bound by its scan and `TOPN`,
which this change does not touch.

**Grouped-sum kernel** (`feat/kernel` against `main` 4505911; machine shared, ±7 % between sets
of rounds; `docs/dev/storage-engine.md` "Grouped-sum kernel"). Integer sums by data id go through an
interleaved kernel: four accumulator copies for few groups, rows counted once per block for all
the columns, a dummy slot for filtered-out rows, a column in one run added from per-slot row
deltas, padded worker accumulators. Grouped scans, cold (median of 5 interleaved rounds, ms
before → after, and end-to-end rows/s of the query after):

| Query | 1 M | 10 M | 10 M rows/s |
|---|---|---|---|
| Q03 (CA by category) | 1.4 → 1.2 | 4.1 → 3.5 | 2.9 G (was 2.4 G) |
| Q04 (CA, Qte by month) | 1.6 → 1.5 | 4.8 → 4.2 | 2.4 G (was 2.1 G) |
| Q05 (CA by store × category) | 16.7 → 17.8 | 20.4 → 20.6 | 0.49 G (formula engine: `ORDER BY`, rows) |
| Q16 (SUMX quantity × related price) | 1.1 → 1.3 | 3.0 → 3.1 | |
| Q19 (CA by region × year) | 1.8 → 1.9 | 4.9 → 5.0 | |

Projected to 100 M (the scan time grows linearly with the rows): Q04 38 → ~33 ms; Q05's scan gains
~3 %, the rest is the formula engine. What would still move the 100 M grouped scans: an
x86-64-v3 build (unpacking, +10–20 %; no `unsafe` dispatch), fusing the two-key map into the
kernel (Q05, Q19), and for Q05 the formula engine.

**Worker pool** (`feat/pool` against `main` b5b9b7a, quiet machine; `docs/dev/storage-engine.md`
"Worker pool"). The scans run on a persistent worker pool instead of starting their threads each
time, and a worker is woken per 64 Ki rows (128 Ki in WSL 2, where waking a worker is slow)
instead of a thread started per 512 Ki rows. Cold, Windows, ms before → after: at 1 M Q03
3.3 → 1.5, Q04 3.9 → 2.1, Q08 2.8 → 1.4, Q10 8.1 → 3.6, Q12 3.1 → 1.4, Q14 3.4 → 1.6, Q18
4.8 → 2.5, Q19 4.1 → 2.1; at 10 M Q04 7.0 → 5.4, Q11 10.7 → 7.8, Q14 6.5 → 5.0, Q16 4.7 → 3.1,
Q21 4.4 → 2.9. No query is slower on Windows. In WSL 2 (Linux release builds, `bench.pbix` copied
into the VM) the only one is Q15 at 1 M (1.7 → 2.0 ms); it was 2.6 ms with 64 Ki rows per worker,
which is why the rows per worker follow the measured wake-up cost. Start does not change (with 5
fresh processes per query at 1 M, the 22 start times sum to 931 → 909 ms), nor does warm.

**`TOPN` over a grouping without building every row** (`feat/topn` against
`feat/report-aggregations` b5b9b7a; `docs/dev/storage-engine.md` "Requests"). Typed first `TOPN` key
and candidate bound, only the kept rows built, lazy query variables for Desktop's `__DS0Core`,
groups of one column listed without counting. Q17 (`TOPN(501, SUMMARIZECOLUMNS(Ventes[ClientKey],
"CA", [CA]), …)`), median of 3 rounds:

| Q17 | Base | `feat/topn` |
|---|---:|---:|
| 1 M cold | 65.3 ms | 29.6 ms |
| 1 M warm | 23.9 ms | 13.7 ms |
| 1 M start | 120 ms | 71 ms |
| 10 M cold | 535 ms | 169 ms |
| 10 M warm | 251 ms | 90 ms |
| 10 M start | 645 ms | 322 ms |

The other 21 queries do not change beyond round-to-round noise (sub-millisecond differences).

Build note: two source trees sharing one `CARGO_TARGET_DIR` can leave the second tree's crates
"fresh" (cargo's dep-info paths are relative to the workspace root and compared by time), so an
A/B "after" binary is rebuilt after touching the changed files and checked by hash.

## A row at a time (2026-12-24)

G643 ([storage engine](storage-engine.md#iterators-shared-between-contexts-preview_eval_itersharedrs-2026-12-24-g643)): the 180 measures of the [twelve
businesses](dax-oracle.md#twelve-businesses-testsbusinesses-g642-2026-12-24), before and after branch
`claude/iterations-shared`, both on the tree of `lead-merge-1224b`. BIcraft's own numbers, measured: optimized builds without
link-time optimization, 4 threads, a Linux cloud machine with 16 GB and nothing else running, one visual at a time, caches emptied before each, one run.
Every answer given is DuckDB's, before and after. *Refused*: past the page's cap of work, or 30 s as a query.

| Measure, 1,000,000 rows | On a page | As a query with its totals |
|---|---:|---:|
| marks: Pupils Passing (`COUNTROWS(FILTER(pupils, [General Average] >= 10))`) | refused → 2.9 s | 48 → 3.4 s |
| marks: Pupils by Band | refused → 2.4 s | refused → 3.5 s |
| marks: First of the Class | refused → 0.51 s | 16.2 → 0.61 s |
| marks: Weakest Subject | refused → 0.06 s | 3.5 → 0.10 s |
| marks: Rank in Class | refused → 0.21 s | 3.1 → 0.20 s |
| marks: Progress | refused → 0.21 s | 1.0 → 0.08 s |
| marks: General Average | 0.45 → 0.18 s | 0.74 → 0.10 s |
| ledger: First Digits (`VALUE(LEFT(Entry[Debit] & "", 1)) IN D`) | refused → 0.31 s | 17.5 → 0.86 s |
| parts: Parts Never Used (`ISEMPTY(RELATEDTABLE(Usage))`) | refused → 1.6 s | 1.5 → 1.9 s |

- **On the page**, 26 of the 180 were refused and 18 are: those 18 are a transition for each row of a large table, another
  lot's. None is newly refused. At 100,000 rows, 17 were and 15 are; Pupils Passing 1.7 → 0.25 s, First Digits 1.1 → 0.07 s, Rank in Class 1.1 → 0.05 s.
- **The cap.** Parts Never Used is the cap alone: it took 0.4 s of scans as a query and was refused for the rows they
  read. What is still refused is refused after 1 to 5 s, where it was 0.3 to 4.
- **Slower.** The visuals that read slower in the single run were run again by turns, four to six times with each build. One is: parts, Class A
  Parts, 0.06 → 0.11 s on the page (0.13 → 0.10 s as a query): its suppliers each show other rows, which are then evaluated for all of them at once and kept.
  The others are level: calls, Calls; stays, Stays and Costly Stays; sessions, Visit Length; subscriptions, Kept a Year and Active Growth; lots, Products Short,
  Age of Stock and Lots below Zero; meters, Peak Load; claims, Paid Triangle and Link Ratio.

## Row expressions on vectors with exact sums (2026-12-25)

[G686](gaps-done.md#g686-the-slowest-questions-of-unseen-data-what-costs-them-2026-12-24-closed-2027-01-01) and
[G772](gaps-done.md#g772-sums-of-doubles-what-is-left-2026-12-24-closed-2027-01-01) on one tree: vectors, arrays of numbers and tagged values all add doubles without an
error, so cost alone chooses the way ([storage-engine.md](storage-engine.md#row-expressions-on-vectors-preview_eval_vectorsrs-2026-12-24-g686)).
BIcraft's own times, Linux, a cloud machine of 4 threads, release builds: `lead-merge-1224b` at 98b67842 (exact sums, no vectors), the vectors
before (`claude/join-the-expressions` at 4042cf3c), and the joined tree, which was also asked without its vectors, then without its arrays either. The `SUMX` questions
of `engine-bench unseen` on the seeds of both lots (377379, 118882, 151385, 317678), known, so they judge what is lost and not how
fast the engine is elsewhere. The builds by turns over the same files, cold, medians of eleven rounds at 1 M rows, five at 10 M, three on one thread, timed by the
client. The joined tree gives the bits of the exact sums everywhere.

| All together, ms | Questions | Exact sums | Vectors before | Joined | its arrays alone | its tagged values alone |
|---|---:|---:|---:|---:|---:|---:|
| 1 M rows | 130 | 917 | 726 | 466 | 898 | 1,087 |
| of an `IF` | 41 | 324 | 270 | 167 | 322 | 443 |
| of a product | 41 | 357 | 248 | 143 | 351 | 387 |
| of a `FILTER` | 41 | 205 | 172 | 132 | 196 | 219 |
| with `RELATED` | 7 | 31 | 35 | 24 | 30 | 37 |
| the median question | 130 | 5.35 | 4.50 | 3.61 | 5.51 | 7.30 |
| 1 M rows, one thread | 62 | 1,142 | 697 | 508 | | |
| 10 M rows, nine models | 24 | 923 | 665 | 493 | 940 | 1,193 |

- **Many cells**, questions written for it (the largest value of a `SUMX` or an `AVERAGEX` by a column of 1,000 to 10,000,000 values, medians of four rounds, two at 10 M): 42 on six models at
  1 M rows 1,437 → 1,088 ms, none slower by a tenth; 27 on four models at 10 M rows 5,395 → 3,331 ms, one slower (by 500,000 cells, 69 → 87 ms).
- **Slower than the exact sums alone by over a tenth** at 1 M rows: `survey 15` (317678) 4.9 → 6.7 ms, `survey 13` 7.6 → 9.3, `claims 06` 6.0 → 6.8 and `sensors 16` 3.6 → 4.1 (118882). At
  10 M: `orders 03` 27.0 → 29.9 and `orders 13` 20.0 → 21.6 (377379), `claims 06` 17.9 → 18.9.
- **The other kinds of questions** (666, seeds 377379 and 118882, 1 M rows): 2,798 and 2,756 ms, the same answers.
- After the times of the table, the number of values a condition is judged for before the rows are read was made to follow the threads (one value per 16
  rows for each thread, the same limit on four): on one thread `claims 06` had gone from 8.1 to 14.4 ms, and no longer does.
- **Not measured**: Windows, more than 4 threads.

## Row expressions on vectors beside products as arrays (2026-12-25)

[G686](gaps-done.md#g686-the-slowest-questions-of-unseen-data-what-costs-them-2026-12-24-closed-2027-01-01) and
[G490](gaps-done.md#g490-the-engine-on-data-it-was-not-tuned-for-2026-12-23-closed-2027-01-01) on one tree: each iterator is tried on vectors, then as arrays of
numbers ([storage-engine.md](storage-engine.md#row-expressions-by-blocks-preview_eval_blocksrs-2026-12-23-g234)). BIcraft's own times, Linux, a
cloud machine of 4 threads, release builds: `lead-merge-1224b` at 0c7ac5f7 (the arrays), `claude/expressions-by-blocks` at b1ef0845 (the
vectors), and the joined tree. Every `SUMX` question of `engine-bench unseen` on the seeds of both lots (377379, 118882, 151385, 317678), which are
known, so they judge what is lost and not how fast the engine is elsewhere. The three builds by turns over the same files, eleven
cold rounds at 1 M rows and three at 10 M, medians, timed by the client. The answers agree but for last digits: the joined tree and the arrays give other bits
to 14 of the 130.

| | Questions | Arrays | Vectors | Joined |
|---|---:|---:|---:|---:|
| 1 M rows, the median question, ms | 130 | 6.85 | 4.60 | 3.71 |
| 1 M rows, all together, ms | 130 | 1,349 | 791 | 625 |
| of an `IF` | 41 | 573 | 255 | 228 |
| of a product | 41 | 475 | 257 | 216 |
| of a `FILTER` | 41 | 262 | 243 | 151 |
| with `RELATED` | 7 | 39 | 36 | 30 |
| 10 M rows, five models, all together, ms | 15 | 3,282 | 638 | 589 |

- **Slower than the faster of the two by over 0.3 ms and a tenth**, 1 M rows: `stock 05` (377379) 3.7 → 6.7 ms, `survey 15` (317678) 4.0 → 6.2, `tasks 05`
  (151385) 3.3 → 5.0, `orders 03` (377379) 3.8 → 5.3, `calls 10` (377379) 3.2 → 3.7. At 10 M rows, fifteen rounds: `stock 24` 11.7 → 20.4 ms, `orders 03` 28.8 → 38.6,
  `ledger 20` (317678) 47 → 60. Most are sums of doubles: the vectors added by task those of one combination of values per 8 to
  32 rows, which now have the digits of the evaluator row after row, as the arrays give them
  ([G744](gaps-done.md#g744-row-expressions-on-vectors-what-is-left-2026-12-24-closed-2027-01-01)).
- **The other kinds of questions** (570, seeds 377379 and 118882, 1 M rows): the median question the same (2.75 and 2.68 ms). 23 looked slower by a tenth
  in five rounds; none was in twenty-one.
- **Not measured**: one thread, Windows, more than 4 threads, 10 M rows of the other models.

## Products of columns and tables of many columns (2026-12-24)

[G490](gaps-done.md#g490-the-engine-on-data-it-was-not-tuned-for-2026-12-23-closed-2027-01-01), causes 7, 11 and 17, and the load of wide tables. BIcraft's own
times, Linux, 4 cores, 16 GB, release builds: the tree this work starts from (`599dffef`) and `203daf0b`.

**Queries.** The 26 queries of each of the fourteen models of `engine-bench unseen`, seeds 151385 and 317678 (drawn for this), 1 M rows: both
builds open at once over the same files, each query cold six times by turns, medians. The medians of the 28 models are ×0.98 to ×1.05.
Of 884 answers (these 728, and six models at 10 M rows) two differ, by 2 × 10^-15 and 3 × 10^-13: sums of doubles
that now have the bits of the evaluator. Run again eleven times each, the 21 products gain ×0.93 to ×9.4, median ×1.9; the two under 1 lose 0.3 ms at most.

| Query (milliseconds) | 1 M rows | 10 M rows |
|---|---|---|
| `claims 01` (151385), two amounts by 750 providers | 139 → 16 | 1,154 → 76 |
| `wide 18` (151385) | 168 → 27 | |
| `sensors 19` (151385), two columns of nearly a million values | 33 → 12 | 609 → 455 |
| `staff 15` (151385) | 17 → 7 | 117 → 44 |
| `orders 07` (151385) | 18 → 8 | |
| `ledger 07` (317678), an amount and a double | 30 → 19 | 247 → 126 |
| `orders 04` (317678) | 62 → 35 | 287 → 155 |
| `orders 19` (317678) | 23 → 18 | 535 → 49 |
| `events 18` (317678) | 25 → 13 | 263 → 152 |
| `survey 18` (317678), an `IF` | 186 → 61 | |
| Star: `ClientKey * ClientKey * ProduitKey` by month, 10^19 to 10^21 | | 3,336 → 179 |
| Star: the same, one total | | 1,354 → 154 |
| Star: `Montant * RELATED(PrixCatalogue)` by month | | 370 → 138 |

The six models at 10 M rows have medians of ×0.96 to ×1.04. `sensors 08` at 10 M rows, 464 → 588 ms in the run, was 626 → 660 when repeated: noise.

**Loading and saving**, `bicraft-cli run` of a model of one table saved as PBIX, time and peak memory of the process:

| Data | Before | After |
|---|---|---|
| `wide`, 201 columns, 1 M rows in 18 partitions (seed 151385) | 87 s, 3.17 GB | 19 s, 2.07 GB |
| The same, 10 M rows in 172 partitions | not run | 135 s, 8.36 GB (a build without link-time optimisation) |
| `wide`, 201 columns, 1 M rows (seed 317678) | 102 s, 3.64 GB | 25 s, 2.21 GB |
| The same, 10 M rows | refused after 414 s, at 11.9 GB: "needs about 10612.2 MB of memory, over the memory limit" | 207 s, 8.76 GB |
| 6 columns, 3 M rows, one file | 0.7 s, 354 MB | 0.6 s, 336 MB |
| 4 columns of texts and numbers nearly all different, 1 M rows, one file | 1.3 s, 630 MB | 1.4 s, 641 MB |
| 150 columns, half of doubles nearly all different, 200,000 rows, one file | 3.9 s, 1,436 MB | 3.7 s, 1,364 MB |
| `claims`, 10 M rows, with its other tables | 120 s, 5.26 GB | 18 s, 3.69 GB |
| `sensors`, 10 M rows | 66 s, 3.66 GB | 9 s, 2.07 GB |
| `events`, 10 M rows | 97 s, 4.10 GB | 20 s, 3.30 GB |
| `ledger`, 10 M rows | 44 s, 1.92 GB | 8 s, 1.25 GB |
| `orders`, 10 M rows | 9 s, 1.23 GB | 6 s, 0.98 GB |

The three single files are medians of three runs by turns; the others one run each. The second is no faster and no smaller: one
partition, one column of a million texts. Tried and not enough alone: the narrow codes, which take 15 % off a wide table of
250,000 rows; the rows kept until every column was encoded were the rest.

## The visuals of twelve businesses by the plan (2026-12-28)

[G643](gaps-done.md#g643-a-measure-for-each-row-of-a-large-table-2026-12-24-closed-2026-12-31): the 180 measures of the [twelve businesses](dax-oracle.md#twelve-businesses-testsbusinesses-g642-2026-12-24) on a page, before and after branch
`claude/table-measures`, by the plan by blocks, and by the former evaluator (`BICRAFT_BATCH=0`). BIcraft's own numbers, measured: optimized builds without link-time optimization, 4 threads, a Linux cloud machine of 16 GB with nothing
else running, one visual at a time, caches emptied before each, one run. Every answer that has a reference is the reference's: all at 1,000,000 rows, 176 at 10,000,000, where the four others are the same by both evaluators.

| On a page | By the plan, before | After | By the former evaluator |
|---|---:|---:|---:|
| 1,000,000 rows: refused | 0 | 0 | 1 |
| over 0.5 s / over 1 s | 15 / 5 | 2 / 0 | 19 / 6 |
| the slowest | 2.3 s | 0.7 s | 7.8 s |
| all of them together | 26.0 s | 11.9 s | over 35 s |
| 10,000,000 rows: refused | 8 | 0 | 20 |

| By the plan, before → after | 1,000,000 rows, page | 10,000,000 rows, page | 10,000,000 rows, a query with its totals |
|---|---:|---:|---:|
| lots: Lots in Stock (`COUNTROWS(FILTER(VALUES(Lot[Lot]), [Stock] > 0))`) | 1.2 → 0.30 s | refused → 3.8 s | 12.5 → 3.4 s |
| lots: Stock Value (`SUMX(Lot, [Stock] * Lot[Unit Cost])`) | 1.2 → 0.43 s | refused → 4.7 s | 13.9 → 2.9 s |
| stays: Readmissions (the next stay of the same patient) | 2.3 → 0.46 s | refused → 4.4 s | 25.4 → 3.8 s |
| calls: Called Again (another call within a day) | 0.63 → 0.30 s | refused → 3.2 s | 25.1 → 3.0 s |
| building: Progress (the last report of each task) | 1.4 → 0.19 s | refused → 2.1 s | 14.4 → 2.3 s |
| building: Schedule Index | 0.79 → 0.30 s | refused → 3.0 s | 15.5 → 3.2 s |
| building: Actual Cost | 0.98 → 0.06 s | refused → 0.25 s | 5.8 → 0.19 s |
| subscriptions: Active Growth | 0.41 → 0.06 s | refused → 0.50 s | 5.5 → 0.49 s |
| subscriptions: Churn | 0.28 → 0.07 s | 5.0 → 0.24 s | 5.0 → 0.23 s |
| subscriptions: Revenue Earned | 1.1 → 0.68 s | 13.0 → 5.7 s | 8.2 → 5.8 s |
| sessions: Visit Length | 0.97 → 0.59 s | 10.6 → 5.6 s | 5.2 → 1.9 s |
| stays: Patient Days | 0.69 → 0.23 s | 8.6 → 3.7 s | 5.0 → 4.1 s |
| ledger: Running Balance | 0.79 → 0.24 s | 8.7 → 3.8 s | 4.8 → 3.6 s |
| claims: Loss Ratio | 0.70 → 0.21 s | 7.1 → 2.4 s | 5.0 → 2.3 s |

- **What changed**: a matrix's totals made of its cells ([subtotals](batch-evaluation.md#subtotals)), rows put in order for the cells that see them and the last value of each cell ([in order](batch-evaluation.md#the-rows-of-a-cell-in-order)), filters that do
  not reach a table no longer parting what is asked of it, conditions on two columns read by a scan for each day where the days are few, and the least and greatest of many cells read on every
  thread.
- **Still slower than by the former evaluator**, at 10,000,000 rows, by more than twice: Expiring in Thirty Days (0.06 → 0.37 s) and Running Balance (0.8 → 3.8 s: the amount of each entry is computed at its account's rate row by row, where the evaluator adds up each day once).
- **Over half a second at 1,000,000 rows**: Visit Length (each visit's first and last moment, by device and day: 236,000 visits) and Revenue Earned (each subscription in each year it runs, an expression of the two).
- **A table visual of three columns of the facts and three measures**, sorted by one of these: at 3,000,000 rows the first window 2.95 → 1.96 s and 1,038 → 687 MB at most; at 6,000,000, 12 to 14 s for each window and none past row 1,000,000 → 4.6 s for
  the first, the others at once, every row; at 10,000,000, 13.9 s for the first and 2.0 GB. The same exported writes its first 30,000 rows in 4.5, 10 and 14.3 s.

## Data view paging (2026-11-06)

`table.rows` (ROADMAP M11.17, docs/dev/mcp.md "Data view reads") against the plain path an app
without paging would take: every row of the table read into JSON (as `dax.evaluate` of the whole
table returns it), sorted with a comparator, then the page sliced. **Measured** with
`cargo test --release -p bicraft-engine --lib table_rows_bench -- --ignored --nocapture`
(`crates/engine/src/preview_rows_tests.rs`), one run, on the machine above (AMD Ryzen AI 9 365,
build slot shared with other jobs): a synthetic table of 10,000,000 rows and 4 columns (whole
number, text with 26 values and blanks, fixed decimal with blanks, date), its codes kept
compressed as a stored model's are (segments of 4,096 rows, bit-packed and RLE). The sorted page
is checked equal to the plain path's.

| Operation | `table.rows` | Plain path | Speedup |
|---|---|---|---|
| First page (100 rows) | 4.2 ms | 11,782 ms | ×2,800 |
| A page in the middle | 0.2 ms | 11,782 ms | ×53,000 |
| Sorted on the decimal column, cold (orders all 10 M rows) | 525 ms | 48,422 ms | ×92 |
| Another page of that sort (the order kept) | 0.7 ms | 48,422 ms | ×74,000 |
| Filtered on two text values (1.46 M rows) and sorted on the text | 128 ms | 48,422 ms (sort only) | ×380 |

The cold sort is two sequential passes over the compressed codes (a counting sort over the
column's ranks) plus the order itself, 40 MB reserved against the memory limit and kept for the
next pages; the plain path holds the whole table as JSON (several GB at 10 M rows).

## Real public files (2026-12-24)

Six of the files of [G578](gaps-done.md#g578-real-public-files-what-is-left-2026-12-24-closed-2027-01-01), on a cloud machine (Linux, 4 cores,
16 GB), one run each, process start included. BIcraft reads the file, builds the column store and writes a compressed PBIX
(`source.load`, `file.save_as`). The build of `bicraft-cli` was `release` without link-time optimisation.

| File | Rows | Listed | Loaded and saved |
|---|---|---|---|
| Epidemiology, CSV, 521 MB | 12,525,825 | 1.3 s, 0.45 GB | 4.0 s, 1.4 GB |
| World Development Indicators, CSV, 198 MB, 65 columns | 377,784 | 1.6 s, 0.25 GB | 3.9 s, 1.7 GB |
| Travel areas, CSV, 253 MB, a polygon in each row | 105,906 | 0.6 s, 0.12 GB | 8.8 s, 1.9 GB |
| GDELT events, tabs, 47 MB, 58 columns | 126,341 | 1.2 s, 0.33 GB | 0.7 s, 0.3 GB |
| Flights, Parquet, 13 MB | 3,000,000 | 0.03 s | 0.6 s, 0.4 GB |
| Cities, JSON, 17 MB | 172,220 | 0.7 s, 0.13 GB | 0.7 s, 0.3 GB |

Listing a Parquet file with 12 nested columns (OpenAlex's institutions, 45 MB, one row group) took 9.4 s and 4.7 GB before
G578, 0.4 s and 0.2 GB after. The polygons cost their compression: 106,000 long texts, no two alike.

## Texts with a value for each row (2026-12-25)

G806, a cloud machine (Linux, 4 cores, 16 GB), release builds before and after run by turns, the files in the system's cache. The register of the
Landsat scenes ([G806](gaps-done.md#g806-texts-with-a-value-for-each-row-loading-and-saving-what-is-left-2026-12-25-closed-2027-01-01)): 9,608,135 rows, 17 columns, three of them texts of 21, 40 and 85 characters with a value for each row.
A load is a new process: the import, then one question that reads every column. Medians of three; one run of each save.

| | Before | After |
|---|---|---|
| Load, the register | 9.2 s (8.9–10.2), 5.1 GB | 3.1 s (3.1–3.3), 4.5 GB |
| Load, the three texts alone | 6.0 s, 3.6 GB | 0.9 s, 2.3 GB |
| Save, the register (1,456 MB) | 31 s, peak 9.3 GB | 33 s, peak 4.5 GB |
| Save, the three texts alone (796 MB, 1,403 MB of texts) | 27 s, peak 8.2 GB | 23 s, peak 2.7 GB |

The 30 questions of the bench asked after the import have the same answers. 29 of them, asked of both builds in turn 15 times, two series: 1.48 s in all, 1.48 before,
none over a tenth slower in either; the 30th (6 s) was timed three times in series of its own, within their spread. The highest memory of the process is 6.6 GB, 7.3 before.
Of eight questions more about the texts alone, the first rows by a text take 520 ms (620 before); the longest text, whose length is asked row by row, 2.06 s (1.90 before); the
others the same time, within a twentieth.

One text column of 5 M rows, drawn: 200 values, about half as many as rows, or one for each row; 12 characters or about 80. The time to the column store, all rows
numbered (`crates/data/examples/load_bench.rs`), medians of five. The encoded column has the same hash before and after in the twelve cases.

| Values | Length | Parquet, before | Parquet, after | CSV, before | CSV, after |
|---|---|---|---|---|---|
| few | short | 30 ms, 54 MB | 32 ms, 54 MB | 91 ms, 116 MB | 80 ms, 116 MB |
| few | long | 29 ms, 62 MB | 30 ms, 62 MB | 185 ms, 123 MB | 191 ms, 120 MB |
| half | short | 314 ms, 310 MB | 288 ms, 254 MB | 322 ms, 325 MB | 298 ms, 232 MB |
| half | long | 518 ms, 852 MB | 450 ms, 660 MB | 472 ms, 796 MB | 444 ms, 620 MB |
| each | short | 237 ms, 386 MB | 93 ms, 212 MB | 256 ms, 384 MB | 120 ms, 209 MB |
| each | long | 419 ms, 1,046 MB | 210 ms, 621 MB | 469 ms, 904 MB | 256 ms, 611 MB |

The two cases of few values that take longer do so within the spread of their runs.

### In several partitions (2026-12-25, G821)

A drawn table of 10 M rows in 13 partitions of CSV, three of its columns texts with a value for each row; load and save as a `.pbix`, one run by turns on
the same kind of machine: 30.3 s and 8.4 GB before, 22.5 s and 3.9 GB after; on one processor 83 and 66 s. A second one: 32.2 s and 7.8 GB, 23.3 s and 3.7 GB.
Tables without such texts take the same time and memory.

## Writing a `.pbix` (2026-12-26)

[G838](../gaps-open.md#g838-a-save-of-large-tables-what-is-left-2026-12-25), a cloud machine (Linux, 4 cores, 16 GB), release builds before and after run by turns, each run a new process: the
Parquet files are imported, then the model is saved to a new `.pbix`, and only that save is timed. The sixteen drawn models of `engine-bench unseen`, on a seed drawn after the build measured (178781),
and the register of the Landsat scenes (9.6 M rows). Medians of two runs, of three for `scenes`; one run on one thread. The highest memory is that of the save.

| Model, 10 M rows | File | Before | After | Memory before | after | One thread, before | after |
|---|---:|---:|---:|---:|---:|---:|---:|
| `calls` | 181 MB | 2.39 s | 1.42 s | 1,073 MB | 823 MB | 6.80 s | 4.54 s |
| `captures` | 653 MB | 15.4 s | 11.3 s | 3,170 MB | 3,170 MB | 51.8 s | 37.4 s |
| `claims` | 230 MB | 4.81 s | 3.15 s | 1,497 MB | 1,362 MB | 13.9 s | 9.59 s |
| `events` | 389 MB | 6.32 s | 3.99 s | 2,575 MB | 2,061 MB | 19.0 s | 12.4 s |
| `gauges` | 73 MB | 0.86 s | 0.46 s | 422 MB | 396 MB | 2.59 s | 1.49 s |
| `ledger` | 153 MB | 2.67 s | 1.47 s | 1,478 MB | 1,453 MB | 9.14 s | 4.85 s |
| `members` | 350 MB | 14.0 s | 7.91 s | 3,853 MB | 2,006 MB | 33.7 s | 24.0 s |
| `meters` | 214 MB | 3.18 s | 1.72 s | 1,645 MB | 1,046 MB | 7.47 s | 4.96 s |
| `orders` | 186 MB | 3.35 s | 1.56 s | 838 MB | 814 MB | 7.51 s | 4.89 s |
| `sensors` | 154 MB | 2.70 s | 1.87 s | 1,109 MB | 857 MB | 7.34 s | 5.28 s |
| `staff` | 40 MB | 0.48 s | 0.25 s | 341 MB | 309 MB | 1.49 s | 0.71 s |
| `stock` | 120 MB | 1.90 s | 1.11 s | 733 MB | 618 MB | 5.20 s | 3.12 s |
| `survey` | 88 MB | 3.01 s | 2.13 s | 586 MB | 580 MB | 8.32 s | 5.75 s |
| `tasks` | 212 MB | 2.97 s | 2.21 s | 968 MB | 972 MB | 9.76 s | 7.06 s |
| `wide` | 2,200 MB | 34.2 s | 29.8 s | 5,567 MB | 5,526 MB | 119.5 s | 101.9 s |
| `zones` | 75 MB | 0.91 s | 0.48 s | 446 MB | 392 MB | 2.91 s | 1.61 s |
| `scenes` | 1,456 MB | 25.2 s | 18.5 s | 4,429 MB | 4,307 MB | 85.5 s | 63.6 s |
| **All** | 6,772 MB | 124.3 s | 89.3 s | | | 392 s | 293 s |

The same models at 1 M rows and the real `flights` (0.34 M): 13.4 s before, 8.6 after on four threads, 37.1 and 24.5 on one; each model takes less time on both.
The files are the same, part by part, but for the ids and the times each save draws.

A save of `scenes` after one measure was added takes 1.97 s, as before: the compressed data is copied. A save with nothing to save writes nothing
([G839](gaps-done.md#g839-what-a-save-writes-again-though-it-did-not-change-2026-12-26-closed-2027-01-01)), except the first one after a new model was saved, 1.2 s here.
`wide` (201 columns) gained least: its rows were more than an import kept, and its files were read twice. Joined with G845, which keeps up to three quarters of the memory limit,
it is saved in 19.6 s and 5,475 MB where the build before took 35.2 s and 5,516 MB (one run by turns); five other models take the time they take above.

## A hundred million rows by the plan by blocks (2026-12-28)

`claude/hundred-million` ([G1003](../gaps-open.md#g1003-what-a-hundred-million-rows-show-of-the-plan-by-blocks-2026-12-28)). A Linux virtual machine of 4 processors and 16 GB, release build, 4 threads, one process at a time, one run of each question then three (two on the drawn models), medians; the answers kept are
forgotten before each (`dax.clear_cache`), aggregations off. *Plan*: `BICRAFT_BATCH=1`. The star of `engine-bench`, and two drawn models of seed 931029, drawn before anything was timed: `stock` (133 M rows in two facts, 100 M in the larger) and `survey` (100 M answers with a comment each, a bridge of
6.7 M rows filtered both ways). Every answer at both sizes was compared with those of another engine: none wrong.

| | Questions | Plan, 10 M | 100 M | Evaluator, 10 M | 100 M | Most memory of the plan, 100 M |
|---|---:|---:|---:|---:|---:|---:|
| Star | 22 | 0.15 s | 1.55 s | 0.11 s | 1.08 s | 2.2 GB |
| `stock` | 30 | 0.36 s | 3.98 s | 0.31 s | 3.71 s | 2.0 GB |
| `survey`, before the correction | 30 | 2.20 s | 18.9 s, one refused | 1.04 s | 17.2 s | 7.4 GB |

- **Over 2 s at 100 M rows**: four columns, one through a bridge, 7.1 s, 2.2 since corrected (6.9 → 2.2 by the engine users have); the first 502 rows of a table of two columns in their order, 4.7 s (the evaluator: 0.1), and of three, refused after 60 s (0.09).
- **Grows by more than the rows**: totals of a column of decimal numbers with 0.9 M values, ×15 to ×35 ([G1002](gaps-done.md#g1002-a-sum-of-decimal-numbers-takes-two-to-three-times-longer-for-each-row-past-32-rows-a-value-2026-12-28-closed-2026-12-29)), all under 0.33 s; distinct customers by region, ×16 (0.11 s). The others by ×5 to ×15.
- **Different values of an expression of a row** (`[Respondent id] * 97.5 + [Question id]`): 2.3 → 1.0 s at 10 M rows, none in 30 s → 10.5 s at 100 M.
- **No other question changed**, at 10 M rows, by strict turns: 171 → 175 ms, 383 → 380, 2,245 → 2,247; four lines of 4 to 12 ms are 0.3 to 1.0 ms slower in 31 rounds.

**Loading and saving** (`bicraft-cli run`, one run, the files in the page cache; the most memory in parentheses):

| | 10 M | 100 M | |
|---|---:|---:|---:|
| Star: CSV read, saved as `.pbix` | 1.02 s (0.69 GB) | 10.9 s (3.5 GB) | ×10.7 |
| `stock`: Parquet read | 0.20 s (0.25 GB) | 1.23 s (1.6 GB) | ×6.2 |
| `stock`: read and saved | 0.72 s (0.53 GB) | 7.13 s (2.5 GB) | ×9.9 |
| `survey`: Parquet read | 0.24 s (0.35 GB) | 1.68 s (2.6 GB) | ×7.0 |
| `survey`: read and saved | 1.61 s (0.86 GB) | 18.8 s (5.1 GB) | ×11.7 |
| Star: opened, a measure added, saved | 0.25 s (0.22 GB) | 1.70 s (1.3 GB) | ×6.8 |

`survey` alone is past ten: a hundred million different texts are numbered and put in order, in memory that no cache holds.

## A session on a small computer (2026-12-29)

G1068, branch `claude/small-machine-plan`. One process of `bicraft-cli mcp` opens a report over the star of `cargo xtask small-machine gen`, looks at it, clicks a slicer, scrolls, changes it, refreshes and saves it, on two cores and in a memory
cgroup without swap (`oracles/open-bench/small_session.py`): the seconds of each step and the most memory the process held during it. A shared virtual machine of 4 cores and 16 GB, Linux, release builds without link-time optimization, one run
each. *0.15.2* is the version published before. Every answer compared is the same in both versions and under every limit. "–": not reached, the process having ended. The columns without a version are a build of the branch before its last three
changes (halves joined as codes, what is not reserved counted); the sessions of 10 and 30 M rows under 2 and 3 GB, asked again on the last build, end the same way in the same times.

| 1 M rows | 4 GB, 0.15.2 | 4 GB | 3 GB, 0.15.2 | 3 GB | 2 GB, 0.15.2 | 2 GB |
|---|---:|---:|---:|---:|---:|---:|
| A page of six visuals | 0.13 s, 97 MB | 0.06 s, 104 MB | 0.13 s, 97 MB | 0.05 s, 110 MB | 0.13 s, 98 MB | 0.05 s, 108 MB |
| The page under a slicer | 0.06 s, 104 MB | 0.02 s, 109 MB | 0.06 s, 102 MB | 0.02 s, 115 MB | 0.07 s, 104 MB | 0.02 s, 113 MB |
| A list of customers, scrolled to row 200,000 | 0.03 s, 104 MB | 0.02 s, 115 MB | 0.03 s, 104 MB | 0.02 s, 121 MB | 0.03 s, 106 MB | 0.02 s, 119 MB |
| A table by three columns, scrolled to row 400,000 | 0.62 s, 199 MB | 0.45 s, 246 MB | 0.59 s, 211 MB | 0.43 s, 252 MB | 0.60 s, 203 MB | 0.43 s, 242 MB |
| The 100 largest sales | 0.10 s, 192 MB | 0.01 s, 178 MB | 0.10 s, 196 MB | 0.01 s, 179 MB | 0.09 s, 199 MB | 0.01 s, 179 MB |
| A calculated column, saved | 0.44 s, 260 MB | 0.15 s, 279 MB | 0.44 s, 263 MB | 0.15 s, 281 MB | 0.43 s, 268 MB | 0.15 s, 274 MB |
| A refresh of every table | 0.66 s, 286 MB | 0.35 s, 284 MB | 0.62 s, 271 MB | 0.35 s, 287 MB | 0.62 s, 278 MB | 0.34 s, 318 MB |
| The page after it | 0.15 s, 286 MB | 0.07 s, 281 MB | 0.15 s, 270 MB | 0.06 s, 284 MB | 0.14 s, 279 MB | 0.06 s, 315 MB |
| A column of nearly as many values as rows, saved | 2.46 s, 340 MB | 0.82 s, 287 MB | 2.48 s, 289 MB | 0.83 s, 296 MB | 2.37 s, 326 MB | 0.78 s, 320 MB |
| A calculated table of as many rows, saved | 1.20 s, 381 MB | 0.80 s, 322 MB | 1.20 s, 352 MB | 0.75 s, 301 MB | 1.15 s, 365 MB | 0.75 s, 328 MB |
| The page under a role | 0.22 s, 269 MB | 0.19 s, 288 MB | 0.21 s, 297 MB | 0.20 s, 267 MB | 0.21 s, 325 MB | 0.19 s, 295 MB |
| A measure, saved | 0.14 s, 308 MB | 0.10 s, 321 MB | 0.13 s, 309 MB | 0.11 s, 303 MB | 0.13 s, 329 MB | 0.10 s, 327 MB |

| 10 M rows | 4 GB, 0.15.2 | 4 GB | 3 GB, 0.15.2 | 3 GB | 2 GB, 0.15.2 | 2 GB |
|---|---:|---:|---:|---:|---:|---:|
| A page of six visuals | 0.73 s, 214 MB | 0.40 s, 278 MB | 0.72 s, 213 MB | 0.37 s, 285 MB | 0.75 s, 211 MB | 0.38 s, 293 MB |
| The page under a slicer | 0.52 s, 286 MB | 0.09 s, 252 MB | 0.51 s, 292 MB | 0.09 s, 288 MB | 0.53 s, 300 MB | 0.09 s, 296 MB |
| A list of customers, scrolled to row 200,000 | 0.55 s, 408 MB | 0.27 s, 324 MB | 0.54 s, 412 MB | 0.29 s, 340 MB | 0.55 s, 414 MB | 0.30 s, 340 MB |
| A table by three columns, scrolled to row 400,000 | 9.70 s, 1048 MB | 2.01 s, 649 MB | 9.54 s, 1050 MB | 2.14 s, 564 MB | 9.48 s, 851 MB | 2.17 s, 578 MB |
| The 100 largest sales | 0.81 s, 933 MB | 0.02 s, 388 MB | 0.81 s, 922 MB | 0.02 s, 439 MB | 0.80 s, 695 MB | 0.02 s, 447 MB |
| A calculated column, saved | 2.79 s, 666 MB | 0.51 s, 632 MB | 2.77 s, 673 MB | 0.50 s, 670 MB | 2.77 s, 544 MB | 0.51 s, 657 MB |
| A refresh of every table | 5.00 s, 646 MB | 2.15 s, 666 MB | 4.97 s, 682 MB | 2.11 s, 693 MB | 4.91 s, 544 MB | 2.14 s, 712 MB |
| The page after it | 0.79 s, 506 MB | 0.38 s, 526 MB | 0.73 s, 509 MB | 0.38 s, 575 MB | 0.73 s, 407 MB | 0.41 s, 602 MB |
| A column of nearly as many values as rows, saved | 24.25 s, 1508 MB | 8.10 s, 833 MB | 23.90 s, 1484 MB | 7.79 s, 836 MB | refused | 7.78 s, 902 MB |
| A calculated table of as many rows, saved | 12.36 s, 2407 MB | 8.69 s, 1823 MB | 12.69 s, 2381 MB | 9.39 s, 1783 MB | **killed** | 9.19 s, 1802 MB |
| The page under a role | 1.24 s, 445 MB | 0.98 s, 488 MB | 1.24 s, 458 MB | 1.01 s, 463 MB | – | 0.98 s, 496 MB |
| A measure, saved | 0.52 s, 693 MB | 0.55 s, 731 MB | 0.53 s, 698 MB | 0.69 s, 689 MB | – | 0.66 s, 605 MB |

| 30 M rows | 4 GB, 0.15.2 | 4 GB | 3 GB, 0.15.2 | 3 GB | 2 GB, 0.15.2 | 2 GB |
|---|---:|---:|---:|---:|---:|---:|
| A page of six visuals | 2.26 s, 523 MB | 0.54 s, 500 MB | 2.28 s, 517 MB | 0.50 s, 500 MB | 2.19 s, 518 MB | 0.53 s, 502 MB |
| The page under a slicer | 1.40 s, 787 MB | 0.29 s, 557 MB | 1.51 s, 788 MB | 0.25 s, 536 MB | 1.28 s, 717 MB | 0.28 s, 559 MB |
| A list of customers, scrolled to row 200,000 | 1.90 s, 798 MB | 1.07 s, 879 MB | 2.12 s, 879 MB | 0.99 s, 849 MB | 1.92 s, 793 MB | 1.08 s, 863 MB |
| A table by three columns, scrolled to row 400,000 | 23.03 s, 2165 MB | 4.40 s, 1057 MB | 23.77 s, 2142 MB | 4.16 s, 1037 MB | 11.39 s, 1890 MB | 4.00 s, 1026 MB |
| The 100 largest sales | 2.63 s, 1798 MB | 0.06 s, 866 MB | 2.84 s, 1732 MB | 0.05 s, 847 MB | refused | 0.06 s, 864 MB |
| A calculated column, saved | 8.24 s, 1256 MB | 1.24 s, 1314 MB | 8.21 s, 1240 MB | 1.33 s, 1219 MB | 8.07 s, 1155 MB | 1.29 s, 1145 MB |
| A refresh of every table | 14.68 s, 1262 MB | 6.39 s, 1293 MB | 14.35 s, 1254 MB | 6.19 s, 1284 MB | 13.80 s, 1286 MB | 6.26 s, 1286 MB |
| The page after it | 2.31 s, 600 MB | 0.53 s, 661 MB | 2.22 s, 585 MB | 0.52 s, 608 MB | 2.25 s, 662 MB | 0.52 s, 585 MB |
| A column of nearly as many values as rows, saved | **killed** | refused | **killed** | refused | **killed** | refused |
| A calculated table of as many rows, saved | refused | refused | refused | refused | refused | refused |
| The page under a role | 2.87 s, 1084 MB | 1.85 s, 1057 MB | 2.63 s, 1059 MB | 1.64 s, 966 MB | 2.65 s, 1068 MB | 1.69 s, 945 MB |
| A measure, saved | 0.63 s, 1220 MB | 0.67 s, 1212 MB | 0.60 s, 1195 MB | 0.76 s, 1123 MB | 0.65 s, 1206 MB | 0.73 s, 1027 MB |

| 30 M rows, 4 GB of which another program holds 2 | 0.15.2 | Now |
|---|---:|---:|
| A page of six visuals | 2.26 s, 517 MB | 0.53 s, 502 MB |
| The page under a slicer | 1.30 s, 741 MB | 0.27 s, 559 MB |
| A list of customers, scrolled to row 200,000 | 2.02 s, 813 MB | 1.09 s, 885 MB |
| A table by three columns, scrolled to row 400,000 | **killed** | 4.23 s, 1059 MB |
| The 100 largest sales | – | 0.06 s, 860 MB |
| A calculated column, saved | – | 1.33 s, 1141 MB |
| A refresh of every table | – | 6.45 s, 1252 MB |
| The page after it | – | 0.54 s, 611 MB |
| The page under a role | – | 1.73 s, 1087 MB |
| A measure, saved | – | 0.70 s, 1024 MB |

- **Nothing is killed under 4, 3 and 2 GB**, where 0.15.2 was in five of these cases. A column or a table of 30 million rows nearly all different is refused, with what it needs and what there is; the file stays as it was.
- **Each command by itself**, two cores, 30 M rows under 1 GB: a load 6.9 s and 817 MB, a save 0.6 s and 185 MB, a calculated column 1.5 s and 715 MB, a refresh 5.3 s and 757 MB, a PDF 2.2 s and 860 MB; a load peaks at 1,217 MB under 2 GB, 911 in 0.15.2.
- **A whole session under 1 GB** does what 10 M rows ask, but for a column and a table of as many values. With 30 M rows it is refused the table by three columns and the save of a calculated column, which 0.15.2 did (6.0 and 8.2 s), and one step was still killed ([G1068](gaps-done.md#g1068-the-new-engine-on-a-small-computer-2026-12-29-closed-2027-01-01)).
- **The window does not freeze.** The desktop app on a virtual screen, two cores, 4 and 2 GB, 10 and 30 M rows (`small_window.py`): while a report opens, a page is shown, a slicer clicked and a long table asked, the longest wait between two frames is 89 ms (102 in 0.15.2). The report of 30 M rows is there after 5.2 s instead of 18.2 under 4 GB, and 6.3 instead of 9.5 under 2.

## A calculated table and a calculated column of many rows (2027-01-02)

Lot `large-work-little-memory` (G438, G506). Release build without link-time optimisation, 4 cores, 16 GB, one run each; BIcraft's own time and peak of resident memory, before and after. Synthetic tables of 5 million rows and five columns: numbers that repeat, texts, nearly all different values.

| `T = SELECTCOLUMNS(…)` of every row, then saved | Before | After | The same table loaded |
|---|--:|--:|--:|
| numbers, `.pbix` | 5.0 s, 1,420 MB | 1.0 s, 484 MB | 0.5 to 0.9 s, 434 to 448 MB |
| texts, `.pbix` | 11.5 s, 2,029 MB | 3.5 s, 616 MB | 1.5 to 2.4 s, 891 to 931 MB |
| nearly all different, `.pbix` | 15.7 s, 2,437 MB | 9.2 s, 1,808 MB | 4.5 to 5.8 s, 1,607 to 1,708 MB |
| numbers, project | 6.4 s, 1,448 MB | 1.9 s, 467 MB | 0.7 s, 297 MB |
| texts, project | 18.7 s, 2,272 MB | 6.0 s, 688 MB | 2.2 s, 730 MB |
| nearly all different, project | 20.8 s, 3,333 MB | 10.2 s, 1,829 MB | 2.8 to 3.4 s, 680 MB |

Distinct counts, sums and first rows are the same in the files of both builds. In a project, the loaded table is refreshed alone.

30 million rows (`cargo xtask small-machine gen --long 30000000`), a column added and saved, under a limit of memory:

| Column | Before | After |
|---|---|---|
| a decimal number of two columns | refused at 3 and 4 GB; 18.0 s, 2,853 MB at 6 GB | 8.4 to 9.4 s, 2,450 MB at 3 GB; refused by name from 1 to 2.8 GB |
| a text of two columns | ended by the system at 3 and 8 GB, refused at 4 | 17 s, 2,070 to 2,190 MB at 3 GB, done at 2.8; refused by name from 1 to 2.5 GB |
| a whole number | refused at 3 and 4 GB; 14.9 s at 8 GB | 7.6 to 11 s, 1,510 MB from 2 GB on; refused by name at 1 GB |

A calculated table of these rows and of that column was refused at 3, 4 and 8 GB. At 3 GB it now takes 14 s and 2,760 MB for numbers, 24 s and 2,220 MB for texts, 14 s and 1,820 MB for whole numbers; refused by name below. Nothing was ended by the system at 1, 2, 2.5 and 3 GB.

A redacted copy: 10 million rows of a star schema from 800 MB on, 495 MB at most (501 before); 30 million rows of two columns from 600 MB on (800 before); 1.5 million long texts from 1,900 MB on. None ended by the system at 14 limits.
