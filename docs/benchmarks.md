# Benchmarks

`cargo xtask bench` measures BIcraft on synthetic models, reports and packages. It can also run
on the local real sample. Each case is measured in two ways:

- **in-process**: the crates are called directly, the way the engine calls them
- **end to end**: through the release `bicraft-cli` binary, process start included

The harness lives in `xtask/src/bench.rs`, the cases in `xtask/src/bench/inproc.rs`, and the
generators in `xtask/src/bench/synth.rs` and `xtask/src/bench/vertipaq.rs`.

`cargo xtask engine-bench` measures BIcraft's DAX evaluator on a star schema from 10 k to 100 M
fact rows and checks its answers against reference results: see
[the DAX engine bench](#the-dax-engine-bench). Two variants add a dimension of millions of rows
and skewed data: [big dimension and skewed data](#big-dimension-and-skewed-data-2026-10-26).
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

1. **`model.validate` grew quadratically with the number of measures** ([gaps](gaps.md) G5).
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

4. **Windows process start and small-file I/O** ([gaps](gaps.md) G23). Worked on 2026-10-14.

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
(`docs/web-deployment.md`, "Concurrency on one workspace"). It reports BIcraft figures only.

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
([formats/data-sources.md](formats/data-sources.md), *Fast CSV loading*). The row, step, time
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
([formats/data-sources.md](formats/data-sources.md), *Fast CSV loading*). Without and with the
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
([formats/data-sources.md](formats/data-sources.md), *Fast Excel and JSON loading*):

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
- **Not changed.** `table.import {csv}`: reading 100,000 rows of the CSV file takes 0.13 s, and reading
  back the `#table` literal made of them 1.31 s (one run).

### Parquet pages decoded straight into the columns (2026-12-23)

The same program over a Parquet file of the same rows (laid out as files usually are: Snappy, a
dictionary per column then plain pages once it is over 1 MiB, row groups of 1,048,576 rows; 142 MB
at 10 M rows), on the machine of 4 threads above with nothing else running, without and with the change in turn, five runs each, same
checksums ([formats/parquet.md](formats/parquet.md), *Large files*):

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
  are decoded and packed by every thread ([formats/data-sources.md](formats/data-sources.md#fast-loading-of-database-files)).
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
  ([formats/data-sources.md](formats/data-sources.md#from-the-columns-to-the-file)). Coding the 10 M rows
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
- **What changed** is in [G262](gaps-open.md#g262-a-large-import-waits-for-its-widest-column-2026-12-23), with what
  is left.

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
(`SUMX(Ventes, IF(Ventes[Quantite] >= 0, Ventes[Montant]))`); neither has been run through
BIcraft yet. Since 2026-12-09 an `IF` of a comparison is sent too, so `dq.pg.rows` uses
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
**over** (slower than the target), **refused** (the case does not run at that size).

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
of reading the whole file into M values ([formats/data-sources.md](formats/data-sources.md),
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
several threads ([formats/data-sources.md](formats/data-sources.md), *Workbook files read as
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
  ([data-sources.md](formats/data-sources.md#postgresql), *Connections*): the whole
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
([model-objects.md](formats/model-objects.md) "DirectQuery evaluation", *Rows read*): building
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
([formats/data-sources.md](formats/data-sources.md), *Steps by blocks*). The same release build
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
several at once and sorts texts on keys made once ([formats/data-sources.md](formats/data-sources.md),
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
  storage engine's caches and kept results, and keeps the data and its dictionaries), median of 3.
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

**Q16 fix, on AC** (`feat/q16`, `docs/storage-engine.md` "Columns in one run"). The kernel merge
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

Aggregations derived from a bench report with one page per query (`docs/storage-engine.md`,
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
- Not measured at 100 M in this round: the 100 M tier, buildable again since G50 lifted the 16,777,216-row cap (2026-12-01), has not been measured with aggregations.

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

### MCP replies in compact form (2026-12-01)

A tool result's text content is now the compact JSON of its `structuredContent`, serialized once
(`docs/mcp.md`, "Errors"), instead of an indented copy. Measured at 10 M rows, the release build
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
  [gaps-done.md](history/gaps-done.md#g281-a-visual-over-several-joined-tables-is-slow-on-mariadb-2026-12-23-closed-2026-12-23)
  for the statements tried.

### Engine changes, before and after (2026-10-24 to 2026-10-25)

Each change was measured as an A/B: the base build and the change, 3 interleaved rounds per tier
(base, change, base, …), median per query over the rounds, 22/22 identical in every round.

**Opening a large PBIX** (`feat/open` 7506c1a against `main` 629c7a0, quiet machine;
`docs/storage-engine.md` "Opening a large PBIX"). The `DataModel` is decompressed once instead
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
of rounds; `docs/storage-engine.md` "Grouped-sum kernel"). Integer sums by data id go through an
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

**Worker pool** (`feat/pool` against `main` b5b9b7a, quiet machine; `docs/storage-engine.md`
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
`feat/report-aggregations` b5b9b7a; `docs/storage-engine.md` "Requests"). Typed first `TOPN` key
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

## Data view paging (2026-11-06)

`table.rows` (ROADMAP M11.17, docs/mcp.md "Data view reads") against the plain path an app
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
