//! The comparisons of this crate with plain loops, run again with every cut and every choice of a way drawn at random
//! (`bicraft_env::seams`, G919): how many rows a task takes, how many groups a range has, when rows are listed, sorted,
//! routed or counted in several copies, how wide the vectors are.
//!
//! `BICRAFT_SEAM_DRAWS` runs more draws, `BICRAFT_FUZZ_SEED` others, `BICRAFT_FUZZ_SHOWN=1` lists the cuts read. `BICRAFT_DRAWN_SEAMS=seed` runs any test of the crate
//! under one draw; those of which way is taken then fail, and only those.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use bicraft_env::seams::{Draw, met, with};

use crate::{every, groups_tests, kernel_tests, tests};

const COMPARISONS: &[(&str, fn())] = &[
    (
        "sums on random shapes",
        kernel_tests::kernel_matches_a_naive_loop_on_random_shapes,
    ),
    ("runs alone", kernel_tests::run_columns_alone_match_a_naive_loop),
    (
        "sums by ranges of groups",
        kernel_tests::sums_by_ranges_of_groups_match_a_naive_loop,
    ),
    (
        "rows noted by a scan",
        kernel_tests::rows_noted_by_a_scan_filter_the_next_ones,
    ),
    (
        "filters on many values",
        kernel_tests::filters_on_columns_of_many_values_keep_their_rows,
    ),
    (
        "rows in order",
        kernel_tests::sums_and_counts_of_rows_in_order_match_a_naive_loop,
    ),
    (
        "distinct values, sorted",
        tests::sparse_distinct_counts_as_the_bitmaps,
    ),
    (
        "filters in any order",
        tests::predicates_in_any_order_select_the_same_rows,
    ),
    (
        "unions of distinct values",
        tests::a_union_counts_the_same_by_bitmap_and_by_sorting,
    ),
    ("lookups", tests::a_column_is_looked_up_as_row_by_row),
    (
        "combinations",
        groups_tests::combinations_are_numbered_in_the_order_of_their_first_rows,
    ),
    (
        "every group",
        every::tests::every_group_is_what_its_rows_add_up_to,
    ),
    (
        "counts by pieces",
        groups_tests::counts_by_pieces_are_the_counts_of_the_rows,
    ),
    ("routed rows", groups_tests::routed_rows_are_those_of_a_plain_scan),
    ("large states", groups_tests::large_states_are_those_of_one_worker),
];

#[test]
fn every_comparison_holds_wherever_the_loops_are_cut() {
    let number = |name: &str, or: u64| {
        let n = bicraft_env::var(name).ok().and_then(|v| v.trim().parse().ok());
        n.unwrap_or(or)
    };
    let (draws, start) = (
        number("BICRAFT_SEAM_DRAWS", 2),
        number("BICRAFT_FUZZ_SEED", 0x0919),
    );
    for k in 0..draws {
        let seed = start.wrapping_mul(1_000).wrapping_add(k);
        for (name, compare) in COMPARISONS {
            let run = || with(Some(Arc::new(Draw::of(seed))), compare);
            assert!(
                catch_unwind(AssertUnwindSafe(run)).is_ok(),
                "{name}: wrong under the cuts drawn from {seed}"
            );
        }
    }
    if number("BICRAFT_FUZZ_SHOWN", 0) == 1 {
        met()
            .iter()
            .for_each(|(name, (all, other))| println!("cut {name} 0 0 {all} {other}"));
    }
    let crossed = met().values().filter(|(_, other)| *other > 0).count();
    assert!(crossed > 30, "{crossed} cuts drawn otherwise");
}
