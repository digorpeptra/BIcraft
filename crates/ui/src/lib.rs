//! The BIcraft app's UI, one for every shell (docs/dev/interface.md, "One interface, two shells"): the window
//! ([`App`]), its report pages drawn by `bicraft-render` at the window's
//! size and DPI with their hit maps, the Model view, the ribbon built from the
//! engine's command registry (`registry`, `ribbon`, `menus`), the fonts, the chrome's language.
//! The native window (`apps/bicraft-desktop`) and the browser page (`apps/bicraft-web`) are thin
//! shells: each gives a [`shell::Shell`] (its data sources, file dialog, settings, title)
//! and runs [`App::logic`] and [`App::ui`] on every frame.
//!
//! Clicks on a page are mapped with the renderer's hit map to the same `view.interact` actions
//! the viewer sends, so a slicer click or a cross-filter gives the viewer's result
//! (`docs/dev/interface.md`, "Clicks and scrolling on a page"). No file, thread or socket is needed here: the crate
//! builds
//! for wasm32 (`cargo xtask webui check`).
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

mod action_words;
pub mod actions;
pub mod aggs_dialog;
pub mod analytics_pane;
pub mod analyze_ui;
pub mod answer;
pub mod app;
pub mod autodetect;
pub mod backstage;
mod bidi;
mod bidi_code;
pub mod bookmarks_pane;
pub mod bulk_dialog;
pub mod canvas;
mod caret;
pub mod cell_select;
pub mod chord_label;
mod colour_picker;
mod command_tips;
pub mod conditional_dialog;
pub mod control;
pub mod cube_tree;
pub mod custom_visuals;
pub mod data_age;
pub mod data_filter;
pub mod data_format_card;
pub mod data_load;
pub mod data_tip;
pub mod data_view;
pub mod date_axis;
pub mod date_table_dialog;
pub mod dax_box;
mod dax_help;
pub mod dax_query;
pub mod dax_query_tools;
mod earlier_visual;
pub mod folding;
pub mod mark_date_dialog;
// the formula bar's DAX text services, shared with the language server (crates/daxlang)
pub use bicraft_daxlang as dax_text;
pub mod decomp_ui;
pub mod diagram;
pub mod dialogs;
mod discard;
pub mod drill;
mod egui_names;
pub mod embed_tokens;
mod empty_state;
mod engine_phrases;
mod engine_words;
pub mod enter_data;
pub mod export_dialog;
pub mod faces;
pub mod fields_dialog;
pub mod file_access;
pub mod filter_pane_ui;
pub mod filters_pane;
mod flash;
pub mod focus;
pub mod focus_table;
pub mod folder_menu;
mod follow;
pub mod fonts;
pub mod form;
pub mod form_current;
mod form_labels;
pub mod format_pane;
pub mod formula;
pub mod gantt_ui;
pub mod get_data;
pub mod group_dialog;
pub mod heat_grid_ui;
pub mod i18n;
mod icon_cache;
pub mod icon_gallery;
pub mod icons;
pub mod identity_ui;
pub mod import_notes;
pub mod interactions;
pub mod kept_page;
pub mod key_tips;
pub mod keyboard;
pub mod laid_text;
pub mod language;
pub mod large_results;
pub mod last_state;
pub mod lineage_ui;
pub mod logo;
pub mod m_box;
pub mod macros_dialog;
pub mod map_keys;
pub mod map_moves;
pub mod measure_tools;
pub mod menus;
pub mod mobile;
pub mod model_explorer;
pub mod model_view;
pub mod motif_ui;
pub mod nav_tree;
mod near_part;
pub mod object_menus;
pub mod offscreen;
pub mod optimize_ui;
pub mod options_dialog;
pub mod options_page;
pub mod other_program;
pub mod outline;
pub mod pack_cards;
pub mod page_tabs;
pub mod pages;
pub mod palette;
pub mod panes;
pub mod param_dialog;
pub mod param_edit;
pub mod parts;
pub mod past_currency;
pub mod pattern_ui;
pub mod perf_pane;
pub mod perspective_dialog;
pub mod phone;
pub mod phone_choices;
pub mod phone_filters;
pub mod phone_foot;
pub mod phone_home;
pub mod phone_sheet;
pub mod phone_tiles;
pub mod phone_visual;
pub mod play;
pub mod plural_rules;
pub mod point_keys;
pub mod pq_cache;
pub mod pq_columns;
pub mod pq_combine;
pub mod pq_deps;
pub mod pq_editor;
pub mod pq_forms;
pub mod pq_live;
pub mod pq_tabs;
pub mod prefs;
pub mod press;
mod problem_rows;
pub mod problems_pane;
pub mod props_pane;
pub mod query_detail;
pub mod quick_dialog;
mod readable;
pub mod reading;
pub mod recovery;
pub mod refresh_policy_dialog;
pub mod refresh_progress;
pub mod registry;
pub mod relationships_dialog;
pub mod remote;
pub mod repair_banner;
pub mod ribbon;
pub mod ribbon_layout;
pub mod rich;
pub mod rich_text;
pub mod role_filter;
pub mod roles_dialog;
mod same_page;
pub mod selection_pane;
pub mod shell;
pub mod shortcuts_list;
pub mod size_card;
pub mod slicer_dropdown;
pub mod slicer_items;
pub mod source;
pub mod source_settings;
pub mod spoken;
pub mod stop_ui;
pub mod storage_ui;
pub mod style_presets;
pub mod sync_pane;
pub mod template_gallery;
mod text_box;
pub mod theme;
pub mod theme_dialog;
pub mod themes_ui;
pub mod title_row;
pub mod tmdl_text;
pub mod tmdl_view;
pub mod translations_dialog;
pub mod typed_path;
pub mod value_icons_ui;
pub mod value_slider;
pub mod value_styles_dialog;
pub mod view_as;
pub mod view_rail;
pub mod viscalc_dialog;
pub mod visual_focus;
pub mod visual_rows;
pub mod visual_scroll;
pub mod visual_table;
pub mod widgets;
pub mod window_words;
mod zones_ui;

pub use app::App;
pub(crate) use bicraft_render::recompose;
pub(crate) use i18n::{tr, trn};

#[cfg(test)]
#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;
#[cfg(test)]
mod tests;
