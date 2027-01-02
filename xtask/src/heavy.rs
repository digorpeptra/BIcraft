//! The nightly test path (`cargo xtask heavy`, `.github/workflows/nightly.yml`; docs/dev/checks.md, "The nightly run"):
//!
//! - [`HEAVY`]: tests left out of `cargo xtask ci` because they are big-volume variants of a
//!   behaviour a gate test already covers at a smaller size;
//! - [`LONG_RUNS`]: gate tests whose loops (fuzz inputs, random cases) take a size from the
//!   environment, run again with many more iterations;
//! - then the desktop app's screenshot tests (`--features gpu-tests`) when wgpu finds an adapter
//!   (`crate::ci`, `gpu_shots`).
//!
//! docs/dev/checks.md, "The nightly run" lists both; a unit test below checks that the lists and the doc agree. A
//! test goes
//! into [`HEAVY`] only when the gate keeps failing on any regression it would catch.

/// One heavy test: its package and its full libtest name (module path included).
#[derive(Debug, Clone, Copy)]
pub struct Heavy {
    pub package: &'static str,
    pub test: &'static str,
    /// Why it is heavy.
    pub why: &'static str,
    /// The gate test(s) that cover the same behaviour at a smaller size.
    pub covered_by: &'static str,
}

/// Tests the gate leaves out (run by `cargo xtask heavy`).
pub const HEAVY: &[Heavy] = &[
    Heavy {
        package: "bicraft-ui",
        test: "tests::speed_ui_tests::a_million_row_report_stays_responsive",
        why: "the UI speed scenarios over a 1,000,000-row report (docs/dev/checks.md)",
        covered_by: "tests::speed_ui_tests::a_large_report_stays_responsive (100,000 rows)",
    },
    Heavy {
        package: "bicraft-ui",
        test: "tests::every_surface_ui_tests::every_surface_in_every_language_and_theme_in_the_smallest_window",
        why: "about 500 dialogs, views, panes and menus in 7 languages and 3 themes",
        covered_by: "tests::every_surface_ui_tests::every_surface_is_readable_and_reached_in_the_smallest_window (each once)",
    },
    Heavy {
        package: "bicraft-ui",
        test: "tests::every_surface_ui_tests::every_surface_in_every_language_and_theme_in_a_large_window",
        why: "about 500 dialogs, views, panes and menus in 7 languages and 3 themes",
        covered_by: "tests::every_surface_ui_tests::every_surface_is_readable_and_reached_in_a_large_window (each once)",
    },
    Heavy {
        package: "bicraft-ui",
        test: "tests::every_surface_ui_tests::every_surface_in_every_language_and_theme_at_150_percent",
        why: "about 500 dialogs, views, panes and menus in 7 languages and 3 themes",
        covered_by: "tests::every_surface_ui_tests::every_surface_is_readable_and_reached_at_150_percent (each once)",
    },
];

/// One longer run of gate tests: the tests of `package` matching the nextest `filter`, with
/// `env` (the loop sizes, about ten times the gate's).
#[derive(Debug, Clone, Copy)]
pub struct LongRun {
    pub package: &'static str,
    pub filter: &'static str,
    pub env: &'static [(&'static str, &'static str)],
}

/// The `fuzz_smoke` binary of `package`, with the count of inputs in `env`.
const fn smoke(package: &'static str, env: &'static [(&'static str, &'static str)]) -> LongRun {
    LongRun {
        package,
        filter: "binary(fuzz_smoke)",
        env,
    }
}

/// Longer runs of the gate's loops. `BICRAFT_FUZZ_SMOKE_ITERS` sets the mutated inputs of every
/// target of a `fuzz_smoke` binary (each target's gate count is in its `smoke::run` call); the
/// value is about ten times the largest gate count of the binary.
pub const LONG_RUNS: &[LongRun] = &[
    // The comparisons of figures first: a run cut by its time has asked them (G1363).
    // Tables that cross the program's own sizes, on one thread and on several.
    LongRun {
        package: "bicraft-engine",
        filter: "test(=preview::general::batch::seams_tests::the_plan_answers_the_same_wherever_its_loops_are_cut)",
        env: &[("BICRAFT_FUZZ_ROWS", "140000"), ("BICRAFT_FUZZ_CASES", "240")],
    },
    // The storage engine and aggregations against the reference evaluator on random models
    // (gate: 240 and 120 cases; percentiles and sums of doubles 240).
    LongRun {
        package: "bicraft-engine",
        filter: "test(=preview::general::storage_fuzz::storage_fuzz_matches_the_reference_evaluator) \
                 | test(=preview::general::aggs_tests::aggregations_fuzz_matches_the_fact) \
                 | test(/^preview::general::percentiles_tests::/)",
        env: &[("BICRAFT_FUZZ_CASES", "2400")],
    },
    // Every fast path against the general evaluator, saved and opened again, and a visual's rows
    // made every way (gate: 240, 96 and 60 cases).
    LongRun {
        package: "bicraft-engine",
        filter: "test(/^preview::general::same_tests::/) - test(/^preview::general::same_tests::more::/)",
        env: &[("BICRAFT_FUZZ_CASES", "2400")],
    },
    // The same of every kind of visual, under roles, and with memory from what an answer needs down to a byte (gate: 120
    // and 60 cases).
    LongRun {
        package: "bicraft-engine",
        filter: "test(/^preview::general::same_tests::more::/)",
        env: &[("BICRAFT_FUZZ_CASES", "1200")],
    },
    // What report visuals ask of models drawn from a seed, against the general evaluator: the
    // answers of the unseen-data bench, never its times (gate: 2 models of 300 rows).
    LongRun {
        package: "bicraft-engine",
        filter: "test(/^preview::general::unseen_tests::unseen_/)",
        env: &[("BICRAFT_UNSEEN_MODELS", "17"), ("BICRAFT_UNSEEN_ROWS", "600")],
    },
    // Every kind of visual, filtered, clicked, read live, on models of every shape, against the query that says the same (gate: one
    // case of 15 to 27, the same rows).
    LongRun {
        package: "bicraft-engine",
        filter: "test(/^preview::visual_query_tests::/)",
        env: &[("BICRAFT_FUZZ_CASES", "3"), ("BICRAFT_FUZZ_SEED", "13280001")],
    },
    // Every cut of the loops and every choice of a way drawn at random (gate: 2 draws; 240, 240 and 120 questions).
    LongRun {
        package: "bicraft-scan",
        filter: "test(/^seams_tests::/)",
        env: &[("BICRAFT_SEAM_DRAWS", "40")],
    },
    LongRun {
        package: "bicraft-engine",
        filter: "test(/^preview::general::batch::seams_tests::/)",
        env: &[("BICRAFT_FUZZ_CASES", "3000")],
    },
    // The questions of each comparison of the plan by blocks over its own models, asked so too (gate: not).
    LongRun {
        package: "bicraft-engine",
        filter: "test(/^preview::general::batch::.*answers?_as_the_general_evaluator$/)",
        env: &[("BICRAFT_FUZZ_CUTS", "2")],
    },
    // The fast paths over the seven models the gate leaves out: 85 s for the last one's 12 queries.
    LongRun {
        package: "bicraft-engine",
        filter: "test(=preview::general::same_tests::every_fast_path_answers_as_the_general_evaluator)",
        env: &[("BICRAFT_FUZZ_SEED", "1514012673"), ("BICRAFT_FUZZ_CASES", "84")],
    },
    // The random comparisons of the plan by blocks with the sizes that ship, which the tests lower elsewhere (G1060; read
    // when the engine is compiled: these runs build it again): over the models of the gate, then over tables and members past
    // those sizes, a question left out past 20 seconds. (The gate asks none of them so.)
    LongRun {
        package: "bicraft-engine",
        filter: "test(/^preview::general::batch::.*answers?_as_the_general_evaluator$/) \
                 | test(/^preview::general::batch::limits_tests::/)",
        env: &[
            ("BICRAFT_REAL_LIMITS", "1"),
            ("BICRAFT_FUZZ_SEED", "10600001"),
            ("BICRAFT_FUZZ_CASES", "960"),
        ],
    },
    LongRun {
        package: "bicraft-engine",
        filter: "test(/^preview::general::batch::.*answers?_as_the_general_evaluator$/)",
        env: &[
            ("BICRAFT_REAL_LIMITS", "1"),
            ("BICRAFT_FUZZ_SEED", "10600002"),
            ("BICRAFT_FUZZ_ROWS", "140000"),
            ("BICRAFT_FUZZ_MEMBERS", "20000"),
            ("BICRAFT_FUZZ_CASES", "48"),
        ],
    },
    // The cells of a visual computed at once against the cells one by one, on random stars (gate:
    // 160 queries).
    LongRun {
        package: "bicraft-engine",
        filter: "test(=preview::general::cells_tests::composite_cells_agree_with_the_cells_one_by_one)",
        env: &[("BICRAFT_FUZZ_CASES", "800")],
    },
    // The storage engine, the TOPN paths and a sorted export at full size (gate: 300 products for
    // the rankings, 10,000 sales for the TOPN tests, 3,000 rows exported).
    LongRun {
        package: "bicraft-engine",
        filter: "test(/^preview::general::(storage_tests::storage_engine_matches_the_reference_|mem_tests::topn_over_a_grouping_)/) \
                 | test(=export_data::tests::an_export_sorted_by_a_value_past_the_grouping_caps_writes_its_first_rows)",
        env: &[
            ("BICRAFT_RANK_PRODUCTS", "1000"),
            ("BICRAFT_TOPN_ROWS", "20000"),
            ("BICRAFT_EXPORT_ROWS", "30000"),
        ],
    },
    // Every time function over odd calendars, each way it is answered (gate: one question of five,
    // two ways of the five).
    LongRun {
        package: "bicraft-engine",
        filter: "test(/^preview::general::odd_calendars_tests::/)",
        env: &[("BICRAFT_CALENDARS", "all")],
    },
    // The scan kernel against a naive loop on random shapes (gate: 64 cases).
    LongRun {
        package: "bicraft-scan",
        filter: "test(=kernel_tests::kernel_matches_a_naive_loop_on_random_shapes)",
        env: &[("BICRAFT_KERNEL_CASES", "640")],
    },
    // Everything else but the readers.
    // Hostile questions over hostile models: an answer or an error in words (gate: 600 and 400 questions).
    LongRun {
        package: "bicraft-engine",
        filter: "test(/^preview::general::batch::hostile_tests::a_(question_made|function_given)/)",
        env: &[("BICRAFT_HOSTILE_CASES", "20000")],
    },
    // Every test of the engine, the random comparisons too, on tables written as the folder of kept tables
    // has them and read back: what a second session works on (gap G904).
    LongRun {
        package: "bicraft-engine",
        filter: "all()",
        env: &[("BICRAFT_TABLE_READ_BACK", "1")],
    },
    LongRun {
        package: "bicraft-engine-tests",
        filter: "all()",
        env: &[("BICRAFT_TABLE_READ_BACK", "1")],
    },
    // The pages of every report, and more drawn from a seed, by the judge of the tests and by the plan by blocks, each
    // gesture on every visual (gate: on the first of each page).
    LongRun {
        package: "bicraft-engine",
        filter: "test(/^pages_both_ways_tests::/)",
        env: &[("BICRAFT_BOTH", "all"), ("BICRAFT_FUZZ_CASES", "36")],
    },
    LongRun {
        package: "bicraft-engine",
        filter: "test(/::pages_tests::/)",
        env: &[("BICRAFT_BOTH", "all")],
    },
    // Random sequences of the commands that change the session, undone and redone (gate: 56; each
    // command has a sequence of its own from 219 on).
    LongRun {
        package: "bicraft-engine-tests",
        filter: "test(/^undo::tests::/)",
        env: &[("BICRAFT_FUZZ_CASES", "1095")],
    },
    // CSV and Parquet files read into packed columns against the value-by-value load (gate: 200
    // and 150 files).
    LongRun {
        package: "bicraft-data",
        filter: "test(/^m::tests_same::/)",
        env: &[("BICRAFT_FUZZ_CASES", "6000")],
    },
    // Random pairs of changes to one project, merged both ways round (gate: 120 pairs a format).
    LongRun {
        package: "bicraft-engine-tests",
        filter: "test(/^merge::pairs::/)",
        env: &[("BICRAFT_FUZZ_CASES", "1200")],
    },
    // Two programs and Git on one file, each program stopped at drawn steps of its saves (gate: 40 sequences).
    LongRun {
        package: "bicraft-engine-tests",
        filter: "test(=two_programs_tests::no_order_of_two_programs_and_git_loses_what_was_saved)",
        env: &[("BICRAFT_FUZZ_CASES", "1000")],
    },
    // Generated files through chains of conversions (gate: 200 chains).
    LongRun {
        package: "bicraft-engine-tests",
        filter: "test(=chains_tests::generated_files_survive_chains_of_conversions)",
        env: &[("BICRAFT_GENERATED_CASES", "3000")],
    },
    // What every command, formatting property and template writes, against the published schemas
    // (gate: the first value accepted of each parameter, four visual types and one template).
    LongRun {
        package: "bicraft-engine-tests",
        filter: "test(/^schemas_tests::/)",
        env: &[("BICRAFT_SCHEMA_RUN", "all")],
    },
    // readers held to roles on 10 to 30 million rows (G484)
    LongRun {
        package: "bicraft-engine",
        filter: "test(/rls_large_tests::/)",
        env: &[("BICRAFT_RLS_ROWS", "30000000")],
    },
    // The values of each group past the rows that a scan holds at once (gate: 40,000 rows).
    LongRun {
        package: "bicraft-scan",
        filter: "test(/rows_past_what_is_held_at_once_are_in_their_groups$/)",
        env: &[("BICRAFT_SCAN_ROWS", "34000000")],
    },
    // The UI soak of seeded random input (docs/dev/checks.md, "What is measured"; gate: 150 actions).
    LongRun {
        package: "bicraft-ui",
        filter: "test(=tests::speed_ui_tests::random_input_keeps_the_window_responsive)",
        env: &[("BICRAFT_UI_SOAK_ACTIONS", "1500")],
    },
    // The desktop app's window left open for days (docs/dev/checks.md, "Long runs of the app"; gate: 6 rounds).
    LongRun {
        package: "bicraft-desktop",
        filter: "test(=a_window_open_for_days_holds_no_more_than_on_the_first)",
        env: &[("BICRAFT_DAY_ROUNDS", "60")],
    },
    // The readers, given hostile bytes.
    smoke("bicraft-abf", &[("BICRAFT_FUZZ_SMOKE_ITERS", "150000")]),
    smoke("bicraft-dax", &[("BICRAFT_FUZZ_SMOKE_ITERS", "400000")]),
    smoke("bicraft-layout", &[("BICRAFT_FUZZ_SMOKE_ITERS", "6000")]),
    smoke("bicraft-mcp", &[("BICRAFT_FUZZ_SMOKE_ITERS", "20000")]),
    smoke("bicraft-metadata", &[("BICRAFT_FUZZ_SMOKE_ITERS", "60000")]),
    smoke("bicraft-opc", &[("BICRAFT_FUZZ_SMOKE_ITERS", "500000")]),
    smoke("bicraft-pbir", &[("BICRAFT_FUZZ_SMOKE_ITERS", "6000")]),
    smoke("bicraft-pbix", &[("BICRAFT_FUZZ_SMOKE_ITERS", "30000")]),
    smoke("bicraft-sqlite", &[("BICRAFT_FUZZ_SMOKE_ITERS", "150000")]),
    smoke("bicraft-tmdl", &[("BICRAFT_FUZZ_SMOKE_ITERS", "100000")]),
    smoke("bicraft-tmsl", &[("BICRAFT_FUZZ_SMOKE_ITERS", "200000")]),
    LongRun {
        package: "bicraft-vertipaq",
        filter: "binary(fuzz_smoke) & not test(=waiting_columns)",
        env: &[("BICRAFT_FUZZ_SMOKE_ITERS", "500000")],
    },
    // (an input stands for up to 400,000 rows, numbered seven ways: the count of the others would take it days)
    LongRun {
        package: "bicraft-vertipaq",
        filter: "binary(fuzz_smoke) & test(=waiting_columns)",
        env: &[("BICRAFT_FUZZ_SMOKE_ITERS", "1500")],
    },
    smoke("bicraft-xpress9", &[("BICRAFT_FUZZ_SMOKE_ITERS", "100000")]),
    // What a server, a file or a person hands the readers added on 2026-12-23. `data` and `engine` hold
    // several targets of unlike cost: ten times the slowest one's count.
    smoke("bicraft-auth", &[("BICRAFT_FUZZ_SMOKE_ITERS", "300000")]),
    smoke("bicraft-bpa", &[("BICRAFT_FUZZ_SMOKE_ITERS", "60000")]),
    smoke("bicraft-controller", &[("BICRAFT_FUZZ_SMOKE_ITERS", "100000")]),
    smoke("bicraft-data", &[("BICRAFT_FUZZ_SMOKE_ITERS", "30000")]),
    smoke("bicraft-engine-tests", &[("BICRAFT_FUZZ_SMOKE_ITERS", "6000")]),
    smoke("bicraft-locale", &[("BICRAFT_FUZZ_SMOKE_ITERS", "400000")]),
    smoke("bicraft-render", &[("BICRAFT_FUZZ_SMOKE_ITERS", "15000")]),
    smoke("bicraft-scripts", &[("BICRAFT_FUZZ_SMOKE_ITERS", "300000")]),
    smoke("bicraft-tsbuild", &[("BICRAFT_FUZZ_SMOKE_ITERS", "15000")]),
    smoke("bicraft-web", &[("BICRAFT_FUZZ_SMOKE_ITERS", "200000")]),
    // What a cloud service answers: the connectors over HTTP.
    smoke("bicraft-amazons3", &[("BICRAFT_FUZZ_SMOKE_ITERS", "500000")]),
    smoke("bicraft-athena", &[("BICRAFT_FUZZ_SMOKE_ITERS", "500000")]),
    smoke("bicraft-azstorage", &[("BICRAFT_FUZZ_SMOKE_ITERS", "500000")]),
    smoke("bicraft-bigquery", &[("BICRAFT_FUZZ_SMOKE_ITERS", "500000")]),
    smoke("bicraft-clickhouse", &[("BICRAFT_FUZZ_SMOKE_ITERS", "500000")]),
    smoke("bicraft-cosmosdb", &[("BICRAFT_FUZZ_SMOKE_ITERS", "500000")]),
    smoke("bicraft-databricks", &[("BICRAFT_FUZZ_SMOKE_ITERS", "500000")]),
    smoke("bicraft-deltasharing", &[("BICRAFT_FUZZ_SMOKE_ITERS", "500000")]),
    smoke("bicraft-fhir", &[("BICRAFT_FUZZ_SMOKE_ITERS", "500000")]),
    smoke("bicraft-kusto", &[("BICRAFT_FUZZ_SMOKE_ITERS", "500000")]),
    smoke("bicraft-opensearch", &[("BICRAFT_FUZZ_SMOKE_ITERS", "500000")]),
    smoke("bicraft-resourcegraph", &[("BICRAFT_FUZZ_SMOKE_ITERS", "500000")]),
    smoke("bicraft-salesforce", &[("BICRAFT_FUZZ_SMOKE_ITERS", "500000")]),
    smoke("bicraft-snowflake", &[("BICRAFT_FUZZ_SMOKE_ITERS", "500000")]),
    smoke("bicraft-trino", &[("BICRAFT_FUZZ_SMOKE_ITERS", "500000")]),
    smoke("bicraft-xmla", &[("BICRAFT_FUZZ_SMOKE_ITERS", "500000")]),
    // What a database or a directory answers on its own protocol.
    smoke("bicraft-db2", &[("BICRAFT_FUZZ_SMOKE_ITERS", "200000")]),
    smoke("bicraft-exasol", &[("BICRAFT_FUZZ_SMOKE_ITERS", "200000")]),
    smoke("bicraft-hana", &[("BICRAFT_FUZZ_SMOKE_ITERS", "200000")]),
    smoke("bicraft-hive", &[("BICRAFT_FUZZ_SMOKE_ITERS", "400000")]),
    smoke("bicraft-ldap", &[("BICRAFT_FUZZ_SMOKE_ITERS", "500000")]),
    smoke("bicraft-mysql", &[("BICRAFT_FUZZ_SMOKE_ITERS", "200000")]),
    smoke("bicraft-oracle", &[("BICRAFT_FUZZ_SMOKE_ITERS", "100000")]),
    smoke("bicraft-postgres", &[("BICRAFT_FUZZ_SMOKE_ITERS", "200000")]),
    smoke("bicraft-sqlserver", &[("BICRAFT_FUZZ_SMOKE_ITERS", "200000")]),
    // What is read beside them: a certificate's state, OData, files of other programs, an editor's messages, a merge.
    smoke("bicraft-http", &[("BICRAFT_FUZZ_SMOKE_ITERS", "200000")]),
    smoke("bicraft-webdata", &[("BICRAFT_FUZZ_SMOKE_ITERS", "200000")]),
    smoke("bicraft-access", &[("BICRAFT_FUZZ_SMOKE_ITERS", "20000")]),
    smoke("bicraft-duckdb", &[("BICRAFT_FUZZ_SMOKE_ITERS", "15000")]),
    smoke("bicraft-parquet", &[("BICRAFT_FUZZ_SMOKE_ITERS", "200000")]),
    smoke("bicraft-powerpivot", &[("BICRAFT_FUZZ_SMOKE_ITERS", "6000")]),
    smoke("bicraft-rdata", &[("BICRAFT_FUZZ_SMOKE_ITERS", "150000")]),
    smoke("bicraft-rdl", &[("BICRAFT_FUZZ_SMOKE_ITERS", "15000")]),
    smoke("bicraft-xpress8", &[("BICRAFT_FUZZ_SMOKE_ITERS", "30000")]),
    smoke("bicraft-lsp", &[("BICRAFT_FUZZ_SMOKE_ITERS", "20000")]),
    smoke("bicraft-diff", &[("BICRAFT_FUZZ_SMOKE_ITERS", "30000")]),
    // Generated models and reports written in every format and read back (gate: 12 to 400 cases).
    LongRun {
        package: "bicraft-tmdl",
        filter: "binary(generated)",
        env: &[("BICRAFT_GENERATED_CASES", "5000")],
    },
    LongRun {
        package: "bicraft-tmsl",
        filter: "binary(generated)",
        env: &[("BICRAFT_GENERATED_CASES", "20000")],
    },
    LongRun {
        package: "bicraft-pbir",
        filter: "binary(generated)",
        env: &[("BICRAFT_GENERATED_CASES", "1500")],
    },
    LongRun {
        package: "bicraft-layout",
        filter: "binary(generated)",
        env: &[("BICRAFT_GENERATED_CASES", "3000")],
    },
    LongRun {
        package: "bicraft-diff",
        filter: "binary(generated)",
        env: &[("BICRAFT_GENERATED_CASES", "6000")],
    },
    LongRun {
        package: "bicraft-pbip",
        filter: "binary(generated)",
        env: &[("BICRAFT_GENERATED_CASES", "1000")],
    },
    LongRun {
        package: "bicraft-pbix",
        filter: "binary(generated)",
        env: &[("BICRAFT_GENERATED_CASES", "600")],
    },
    LongRun {
        package: "bicraft-pbixwriter",
        filter: "binary(generated)",
        env: &[("BICRAFT_GENERATED_CASES", "2000")],
    },
];

/// Whether `r` has limits that are read when the engine is compiled: it, and all that holds it, is compiled again for it, and once more
/// for what follows.
fn compiled_apart(r: &LongRun) -> bool {
    r.env.iter().any(|(k, _)| *k == "BICRAFT_REAL_LIMITS")
}

/// What part `n` of `of` runs: its long runs, dealt in turn among the parts before the last, and whether it runs the rest (the
/// heavy tests, the counted instructions, the screenshots), which the last does. One part alone runs all. Those compiled apart
/// are together in one part, and first: one build more there, where each of two parts had two (G1486).
pub fn share(n: usize, of: usize) -> (Vec<&'static LongRun>, bool) {
    let dealt = of.saturating_sub(1).max(1);
    let apart = LONG_RUNS.iter().filter(|r| n == dealt && compiled_apart(r));
    let others = LONG_RUNS.iter().filter(|r| !compiled_apart(r)).enumerate();
    let mine = others.filter(|(i, _)| i % dealt + 1 == n).map(|(_, r)| r);
    (apart.chain(mine).collect(), n == of)
}

/// nextest filter expression of the heavy tests.
pub fn include_filter() -> String {
    if HEAVY.is_empty() {
        return "none()".to_string();
    }
    HEAVY
        .iter()
        .map(|t| format!("(package({}) & test(={}))", t.package, t.test))
        .collect::<Vec<_>>()
        .join(" | ")
}

/// nextest filter expression of every other test (the gate's).
pub fn exclude_filter() -> String {
    format!("not ({})", include_filter())
}

/// libtest arguments that skip the heavy tests (`cargo test -- ARGS`). `--skip` matches
/// substrings, so each name is the full path of a test, unique in the workspace.
pub fn skip_args() -> Vec<String> {
    HEAVY
        .iter()
        .flat_map(|t| ["--skip".to_string(), t.test.to_string()])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A merge had left five of them twice: the same questions, drawn from the same seeds.
    #[test]
    fn no_long_run_is_listed_twice() {
        let mut seen = std::collections::BTreeSet::new();
        for r in LONG_RUNS {
            assert!(seen.insert((r.package, r.filter, r.env)), "{r:?}");
        }
    }

    #[test]
    fn filters_are_complements() {
        let inc = include_filter();
        assert_eq!(exclude_filter(), format!("not ({inc})"));
        for t in HEAVY {
            assert!(inc.contains(&format!("package({})", t.package)), "{inc}");
            assert!(inc.contains(&format!("test(={})", t.test)), "{inc}");
        }
        assert_eq!(skip_args().len(), 2 * HEAVY.len());
    }

    /// Every long run is in one part and the rest in one, however many parts there are.
    #[test]
    fn the_parts_share_out_the_nightly_once() {
        for of in 1..5 {
            let parts: Vec<_> = (1..=of).map(|n| share(n, of)).collect();
            let runs: usize = parts.iter().map(|(runs, _)| runs.len()).sum();
            let at: std::collections::HashSet<_> = parts
                .iter()
                .flat_map(|(runs, _)| runs)
                .map(|r| std::ptr::from_ref(*r))
                .collect();
            assert_eq!((runs, at.len()), (LONG_RUNS.len(), LONG_RUNS.len()));
            assert_eq!(parts.iter().filter(|(_, rest)| *rest).count(), 1);
            // (the engine is compiled once more, in one part: the runs of other limits are together, before the others)
            let changes = |runs: &[&LongRun]| {
                let apart: Vec<bool> = runs.iter().map(|r| compiled_apart(r)).collect();
                apart.windows(2).filter(|w| w[0] != w[1]).count()
            };
            let all: Vec<usize> = parts.iter().map(|(runs, _)| changes(runs)).collect();
            assert_eq!(all.iter().sum::<usize>(), 1, "{all:?}");
        }
    }

    #[test]
    fn names_are_unique_full_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for t in HEAVY {
            assert!(seen.insert(t.test), "{} listed twice", t.test);
            assert!(!t.test.contains(' ') && !t.package.is_empty(), "{t:?}");
            assert!(!t.why.is_empty() && !t.covered_by.is_empty(), "{t:?}");
        }
    }

    /// A reader fuzzed in the gate is fuzzed longer at night: a crate left off the list would say nothing.
    #[test]
    fn every_smoke_test_runs_longer_at_night() {
        let crates = crate::root().join("crates");
        let mut left = Vec::new();
        for e in std::fs::read_dir(crates).unwrap() {
            let dir = e.unwrap();
            if !dir.path().join("tests/fuzz_smoke.rs").exists() {
                continue;
            }
            // (the tests of the engine are a package of their own)
            let package = match dir.file_name().to_str().unwrap() {
                "layout-bb" => "bicraft-layout".to_string(),
                "engine" => "bicraft-engine-tests".to_string(),
                name => format!("bicraft-{name}"),
            };
            let runs = |r: &LongRun| r.package == package && r.filter.contains("binary(fuzz_smoke)");
            if !LONG_RUNS.iter().any(runs) {
                left.push(package);
            }
        }
        assert!(left.is_empty(), "not in LONG_RUNS: {left:?}");
    }

    #[test]
    fn long_runs_name_workspace_packages() {
        let root = crate::root();
        for r in LONG_RUNS {
            assert!(r.package.starts_with("bicraft-"), "{r:?}");
            assert!(!r.env.is_empty() && !r.filter.is_empty(), "{r:?}");
            let dir = r.package.trim_start_matches("bicraft-");
            let dir = if dir == "layout" { "layout-bb" } else { dir };
            let app = root.join("apps").join(r.package);
            assert!(root.join("crates").join(dir).is_dir() || app.is_dir(), "{r:?}");
        }
    }

    /// docs/dev/checks.md names every heavy test and every long run's package and variable.
    #[test]
    fn the_doc_lists_the_nightly_path() {
        let doc = std::fs::read_to_string(crate::root().join("docs/dev/checks.md")).unwrap();
        for t in HEAVY {
            assert!(
                doc.contains(&format!("`{}`", t.test)),
                "docs/dev/checks.md does not list `{}`",
                t.test
            );
        }
        for r in LONG_RUNS {
            for (k, v) in r.env {
                assert!(
                    doc.contains(&format!("`{}`", r.package)) && doc.contains(&format!("{k}={v}")),
                    "docs/dev/checks.md does not list the long run of `{}` ({k}={v})",
                    r.package
                );
            }
        }
    }
}
