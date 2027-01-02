//! The engine's report tests that need only its public API: the report commands and checks,
//! repairs, bound values, usage, themes, interactions, filters and the snapshot. An integration
//! test links the library already built instead of compiling it again under `cfg(test)`
//! (docs/dev/checks.md, "Where engine tests go"). Each file keeps the module path it had inside the
//! crate, so the test names do not change.
//! `#[path = "."]` on an inline module keeps its files next to `main.rs` (a path through the
//! module's missing directory, `module/../file.rs`, does not resolve on Linux).

/// The folder of `bicraft-engine`: the package of these tests is `crates/engine-tests`.
const ENGINE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../engine");

#[path = "../../../../testsupport/tempdir.rs"]
mod tempdir;
#[path = "../../../../testsupport/viewer_page.rs"]
mod viewer_page;

mod analyze_point_tests;
mod axis_units_tests;
mod blank_member_tests;
mod bound_values_tests;
mod builtin_visuals_tests;
mod bvis_tests;
mod calc_groups_same_tests;
mod canvas_edit_tests;
mod chart_pack_tests;
mod combo_secondary_axis_tests;
mod custom_visual_tests;
mod cuts_tests;
mod direction_tests;
mod dynamic_format_tests;
mod every_row_tests;
mod field_swap_tests;
mod filter_order_tests;
mod filter_pane_format_tests;
mod format_painter_tests;
mod gantt_tests;
mod heat_grid_tests;
mod icons_tests;
mod identity_drawing_tests;
mod identity_tests;
mod inspiration_tests;
mod item_scroll_tests;
mod kept_once_tests;
mod legend_scroll_tests;
mod look_earlier_tests;
mod look_minimal_tests;
mod many_rows_tests;
mod map_tests;
mod matrix_tests;
mod measure_filter_tests;
mod motifs_tests;
mod near_tests;
mod no_made_up_tests;
mod ols_tests;
mod optimize_tests;
mod overflow_g165_tests;
mod own_exact_tests;
mod own_formats_tests;
#[path = "../../../../testsupport/own_sizes.rs"]
mod own_sizes;
mod own_sizes_tests;
mod own_stress_tests;
mod own_visual_interactions_tests;
mod page_sql_tests;
mod page_view_tests;
mod patterns_tests;
mod redraw_tests;
mod report_lint_tests;
mod report_look_checks_tests;
mod report_measures_named_tests;
mod report_settings_tests;
mod report_tests;
mod scatter_groups_tests;
mod scatter_many_tests;
mod scatter_scales_tests;
mod scatter_zones_tests;
mod schemas_tests;
mod shape_map_tests;
mod slicer_levels_tests;
mod spec_visual_tests;
mod sums_tests;
mod table_pack_tests;
mod templates_checks_tests;
mod templates_tests;
mod usage_tests;
mod value_icons_tests;
mod value_styles_tests;
mod viewer_templates_tests;
mod visual_contrast_tests;
mod visual_languages_tests;
mod visual_look_tests;
mod visual_project_tests;
mod visual_runtime_tests;
mod waterfall_gauge_tests;
mod wider_as_desktop_tests;
mod wider_tests;
mod zones_drawing_tests;
mod zones_tests;

#[path = "."]
mod interact {
    #[path = "interact_drill_desktop_tests.rs"]
    mod drill_desktop_tests;
    #[path = "interact_drill_tests.rs"]
    mod drill_tests;
    #[path = "interact_g29_desktop_tests.rs"]
    mod g29_desktop_tests;
    #[path = "interact_g29_highlights_tests.rs"]
    mod g29_highlights_tests;
    #[path = "interact_tests.rs"]
    mod tests;
    #[path = "interact_view_as_tests.rs"]
    mod view_as_tests;
}
#[path = "."]
mod preview {
    #[path = "preview_filters_tests.rs"]
    mod filters_tests;
    #[path = "group_data_tests.rs"]
    mod group_data_tests;
    #[path = "include_exclude_tests.rs"]
    mod include_exclude_tests;
}
#[path = "."]
mod report_checks {
    #[path = "report_checks_tests.rs"]
    mod tests;
}
#[path = "."]
mod report_repair {
    #[path = "report_repair_tests.rs"]
    mod tests;
}
#[path = "."]
mod snapshot {
    #[path = "snapshot_tests.rs"]
    mod tests;
    #[path = "."]
    mod details {
        #[path = "snapshot_visual_tests.rs"]
        mod tests;
    }
}
#[path = "."]
mod theme_edit {
    #[path = "theme_edit_tests.rs"]
    mod tests;
}

mod buttons_tests;
mod events_tests;
mod rich_tests;
mod ring_tests;
mod story_tests;
