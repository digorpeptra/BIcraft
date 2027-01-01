//! BIcraft's look keeps its Minimal preset the earlier drawing (docs/formats/visual-look.md):
//! every golden case of the fourteen visuals (chart visuals, chart pack, Spec visual) laid out under
//! Minimal hashes to what it hashed before the look's second pass (main 8e665c46, 2026-11-24),
//! so a change to Modern or Bold cannot move a Minimal primitive. The hashes are in
//! `look_minimal.json`; `BICRAFT_BLESS_MINIMAL=1` rewrites them, only for a deliberate change of
//! the Minimal drawing. The Sankey cases whose links skip a column are the one deliberate change
//! since: such links now pass through waypoints in the columns between (a layout fix, G113, made
//! under every preset), listed in [`ROUTED`]; and the cases that ask for BIcraft's colours, which
//! draw its new palette ([`BICRAFT_COLORS`]); and the slope chart whose labels moved apart, which
//! draws leader lines to them (G110, [`LEADERS`]); and the Spec cases over two measures whose
//! marks read only the first, which now draw the second as its own series (G119, [`SERIES`]); and
//! the dumbbell whose margins now hold its widest value labels and the Sankey cases whose labels
//! now sit beside their nodes off the ribbons ([`LABELS`]); and the Venn diagrams of five sets,
//! which draw four of them as ellipses (G109, [`FOUR_SETS`]); and French cases whose numbers
//! now take French marks ([`FRENCH_MARKS`]); and the bullets, whose bands are one translucent
//! colour instead of grey shades (G146, [`BULLET_BANDS`]); and the cases whose last x tick label
//! now stays 1 px inside the edge (R49, [`EDGE_TICKS`]); and the empty visuals, which say why, with
//! the blank category, which has a name (G534, [`SAID`]); and the cases whose texts lay over one
//! another or over a mark, which now give way (G1016, [`ROOM`]); and the visuals too small to draw,
//! which count the rows they leave out (G1065, [`TOO_SMALL`]); and the calendars, whose scale stands
//! under their days, and the Venn diagrams, whose circles are larger and their counts clear of the
//! edges (G1219, [`FAULTS`]); and the cases with a legend, or with a
//! text on a fill that the dark ink reads better on (G1212, [`LEGENDS`]); and the organization charts
//! whose long names are whole (G1214, [`NAMES`]). A report that holds an earlier version keeps what it had
//! (`look_earlier_tests.rs`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use bicraft_render::{bvis, chart_pack, spec};
use serde_json::{Value, json};

/// Cases drawn differently under Minimal on purpose since the hashes were taken: Sankey links
/// that skip a column routed through waypoints (G113, 2026-11-24).
const ROUTED: &[&str] = &[
    "chart_pack/look_sankey_bold",
    "chart_pack/look_sankey_theme",
    "chart_pack/sankey_basic",
    "chart_pack/sankey_options",
    "chart_pack/sankey_fixed_no_labels",
];

/// Cases that ask for BIcraft's colours (`palette: bicraft`) under Minimal: they draw BIcraft's
/// palette, whose colours changed with the look's second pass (2026-11-24); without that option
/// Minimal keeps the earlier palette.
const BICRAFT_COLORS: &[&str] = &["bvis/look_dumbbell_bicraft", "spec/look_combo_flat"];

/// Cases whose labels are moved from their dots: since 1.3.1.0 each moved label has a thin leader
/// line under every preset (G110, 2026-11-24).
const LEADERS: &[&str] = &["bvis/slope_crowded"];

/// Spec cases over two measures whose marks are plain series of the first: since 1.5.0.0 each
/// other measure is drawn as its own series, with a legend when there is room (G119, 2026-11-25).
const SERIES: &[&str] = &[
    "spec/area_time",
    "spec/bar",
    "spec/by_category",
    "spec/look_bar_bold",
    "spec/no_axes_tiny",
    "spec/x_text_rule",
];

/// Cases whose labels are placed anew under every preset (2026-11-26): the dumbbell's margins hold
/// its widest value labels (1.3.5.0), the Sankey's labels sit beside their nodes on the outer side,
/// off the ribbons (1.3.7.0). The Sankey cases of [`ROUTED`] changed again too.
const LABELS: &[&str] = &[
    "bvis/dumbbell",
    "chart_pack/sankey_crossing",
    "chart_pack/sankey_cycle_fr",
    "chart_pack/sankey_dates_fr",
];

/// Venn diagrams of more than three sets: since 1.3.6.0 the four largest are drawn as ellipses
/// under every preset, where the earlier drawing kept three circles (G109, 2026-12-01).
const FOUR_SETS: &[&str] = &["chart_pack/venn_more_fr"];

/// French cases whose numbers take French marks under every preset since 2026-12-02 (G110,
/// G117): a Marimekko's percent axis writes `25 %` with a no-break space, as Desktop's French
/// culture does.
const FRENCH_MARKS: &[&str] = &["chart_pack/mekko_dates"];

/// Bullet cases whose bands are now one translucent colour, the value's by default, instead of
/// opaque grey shades, under every preset (G146, 2026-12-03: the report templates asked for no
/// grey track).
/// Cases whose last x tick label is now kept 1 px inside the visual's edge, a percent sign
/// counted at its drawn width (R49, 2026-12-03: "150%" was clipped on a bullet).
const EDGE_TICKS: &[&str] = &["bvis/box_horizontal", "bvis/hist_size"];

const BULLET_BANDS: &[&str] = &[
    "bvis/bullet_bands",
    "bvis/bullet_dates_fr",
    "bvis/bullet_dates_months",
    "bvis/bullet_dates_time",
    "bvis/bullet_narrow",
    "bvis/bullet_negative",
    "bvis/bullet_rows",
    "bvis/bullet_vertical",
    "bvis/bullet_vertical_negative",
    "bvis/look_bullet_minimal_rounded",
    "bvis/look_bullet_theme",
];

/// Cases without a value to draw, which say so instead of drawing nothing or an axis of nothing,
/// the blank category written "(Blank)" and the negative values counted under the drawing, under
/// every preset (G462, G534, 2026-12-24).
const SAID: &[&str] = &[
    "bvis/dumbbell_empty",
    "chart_pack/empty_calendar",
    "chart_pack/empty_org",
    "chart_pack/empty_sankey",
    "chart_pack/mekko_one_series",
    "chart_pack/mekko_zero",
    "spec/empty_data",
];

/// Cases where a text lay over another or over the organization chart's button, or was cut to one
/// letter: every other one is now drawn, or it stands clear, under every preset (G1016, 2026-12-28).
const ROOM: &[&str] = &[
    "chart_pack/calendar_small_options",
    "chart_pack/mekko_many",
    "chart_pack/org_compact",
    "chart_pack/org_slots",
    "spec/color_by_value",
    "spec/time_legend",
];

/// Organization charts with a name too long for its box: it is on two lines, or its box is wider,
/// where it was cut, under every preset (G1214, 2026-12-30).
const NAMES: &[&str] = &[
    "chart_pack/org_basic",
    "chart_pack/org_dates",
    "chart_pack/org_wide",
];

/// Calendars whose scale stands just under their days, and Venn diagrams with larger circles beside
/// their legend and counts clear of the edges, under every preset (G1219, 2026-12-30).
const FAULTS: &[&str] = &[
    "chart_pack/calendar_months",
    "chart_pack/calendar_months_span",
    "chart_pack/calendar_sunday_fr",
    "chart_pack/calendar_two_years_fr",
    "chart_pack/calendar_year",
    "chart_pack/look_calendar_bold",
    "chart_pack/look_venn_bold",
    "chart_pack/venn_proportional",
    "chart_pack/venn_proportional_apart",
    "chart_pack/venn_proportional_inside",
    "chart_pack/venn_three",
    "chart_pack/venn_two",
];

/// Cases whose legend stands 11 px from what follows it, its swatches in the shape of their marks, and
/// cases whose dark text on a fill is black, under every preset (version 2.0.0.0, G1212, 2026-12-30).
const LEGENDS: &[&str] = &[
    "bvis/dumbbell_dates",
    "bvis/dumbbell_plain",
    "chart_pack/calendar_months",
    "chart_pack/calendar_months_span",
    "chart_pack/calendar_two_years_fr",
    "chart_pack/look_calendar_bold",
    "chart_pack/look_mekko_theme",
    "chart_pack/look_venn_bold",
    "chart_pack/mekko_basic",
    "chart_pack/mekko_no_legend",
    "chart_pack/mekko_sorted_axis",
    "chart_pack/venn_dates",
    "chart_pack/venn_no_counts",
    "chart_pack/venn_one",
    "chart_pack/venn_proportional",
    "chart_pack/venn_proportional_apart",
    "chart_pack/venn_proportional_inside",
    "chart_pack/venn_three",
    "chart_pack/venn_two",
    "spec/combo",
    "spec/legend_dates_fr",
    "spec/line_gap",
    "spec/time_dates_fr",
];

/// FNV-1a, 64 bits, of the layout's JSON text.
fn fnv(s: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Sets `obj[key]` to `v`, making `obj` an object first when it is not one.
fn put(obj: &mut Value, key: &str, v: Value) {
    if !obj.is_object() {
        *obj = json!({});
    }
    if let Some(o) = obj.as_object_mut() {
        o.insert(key.into(), v);
    }
}

/// Every golden case laid out under Minimal, as `family/name → hash`.
fn minimal_hashes() -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (name, kind, mut input, w, h) in crate::chart_pack_tests::cases() {
        let mut o = input.get("options").cloned().unwrap_or(Value::Null);
        put(&mut o, "stylePreset", json!("minimal"));
        if kind == "org" {
            // since 1.4.9.0 a tree too large to be read is moved under every preset (G109,
            // 2026-12-23); drawn whole, it is what it was
            put(&mut o, "whole", json!(true));
            // since G1214 a tree left to itself grows across where more names are whole that way;
            // growing down, it is what it was
            if o.get("leftToRight").is_none() {
                put(&mut o, "treeDirection", json!("down"));
            }
        }
        put(&mut input, "options", o);
        let got = chart_pack::layout(kind, &input, w, h).json();
        out.insert(format!("chart_pack/{name}"), fnv(&got.to_string()));
    }
    for (name, kind, data, mut opts, w, h) in crate::bvis_tests::cases() {
        let mut s = opts.get("style").cloned().unwrap_or(Value::Null);
        put(&mut s, "preset", json!("minimal"));
        put(&mut opts, "style", s);
        let got = bvis::layout_json(kind, &bvis::Data::from_json(&data), &opts, w, h);
        out.insert(format!("bvis/{name}"), fnv(&got.to_string()));
    }
    for (name, mut sp, data, w, h) in crate::spec_visual_tests::cases() {
        if w <= 0.0 {
            continue;
        }
        let mut s = sp.get("style").cloned().unwrap_or(Value::Null);
        put(&mut s, "preset", json!("minimal"));
        put(&mut sp, "style", s);
        let got = match spec::parse(&sp) {
            Ok(s) => spec::layout_json(&s, &spec::SpecData::from_json(&data), w, h),
            Err(e) => json!({"error": e}),
        };
        out.insert(format!("spec/{name}"), fnv(&got.to_string()));
    }
    out
}

/// Visuals too small to draw their data, empty before: since 2026-12-29 they say so (G1065).
const TOO_SMALL: &[&str] = &["bvis/hist_too_small", "chart_pack/org_tiny", "spec/too_small"];

/// An org chart's boxes say what they hold since 2026-12-31, dimmed with them (G114); the drawing is as it was.
const BOXES: &[&str] = &[
    "chart_pack/look_org_bold",
    "chart_pack/look_org_theme",
    "chart_pack/org_levels",
    "chart_pack/org_numeric_ids",
    "chart_pack/org_toggled",
];

fn hashes_path() -> PathBuf {
    Path::new(crate::ENGINE).join("tests/report/look_minimal.json")
}

#[test]
fn minimal_draws_what_it_drew_before() {
    let got = minimal_hashes();
    let path = hashes_path();
    if bicraft_env::var_os("BICRAFT_BLESS_MINIMAL").is_some() {
        let text = serde_json::to_string_pretty(&got).unwrap();
        std::fs::write(&path, text + "\n").unwrap();
    }
    let want: BTreeMap<String, String> = serde_json::from_str(
        &std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{}: {e} (BICRAFT_BLESS_MINIMAL=1 writes it)", path.display())),
    )
    .unwrap();
    let mut errors = Vec::new();
    for (name, hash) in &got {
        match want.get(name) {
            // a case added since the hashes were taken has none
            None => {}
            Some(w)
                if ROUTED.contains(&name.as_str())
                    || BICRAFT_COLORS.contains(&name.as_str())
                    || LEADERS.contains(&name.as_str())
                    || SERIES.contains(&name.as_str())
                    || LABELS.contains(&name.as_str())
                    || FOUR_SETS.contains(&name.as_str())
                    || FRENCH_MARKS.contains(&name.as_str())
                    || BULLET_BANDS.contains(&name.as_str())
                    || SAID.contains(&name.as_str())
                    || ROOM.contains(&name.as_str())
                    || NAMES.contains(&name.as_str())
                    || FAULTS.contains(&name.as_str())
                    || TOO_SMALL.contains(&name.as_str())
                    || EDGE_TICKS.contains(&name.as_str())
                    || LEGENDS.contains(&name.as_str())
                    || BOXES.contains(&name.as_str()) =>
            {
                assert_ne!(
                    w, hash,
                    "{name} is listed as changed on purpose but draws as before"
                );
            }
            Some(w) if w != hash => errors.push(format!("{name}: Minimal changed")),
            Some(_) => {}
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
    // the hashes cover every case they were taken for
    for name in want.keys() {
        assert!(got.contains_key(name), "{name}: no longer a golden case");
    }
}
