//! The Gantt visual (docs/formats/gantt.md): the lines of the list, the time line's units and
//! bounds, bars, milestones and progress where the layout puts them, collapsed categories,
//! shaded week days, the hit map, and hostile snapshots. Synthetic data only.

use std::collections::HashMap;

use serde_json::{Value, json};

use super::*;

fn data() -> Value {
    json!({"status": "ok",
        "columns": [
            {"name": "Phase", "role": "Category", "kind": "column", "data_type": "string"},
            {"name": "Task", "role": "Task", "kind": "column", "data_type": "string"},
            {"name": "Start", "role": "StartDate", "kind": "aggregation", "function": "Min", "data_type": "dateTime"},
            {"name": "End", "role": "EndDate", "kind": "aggregation", "function": "Max", "data_type": "dateTime"},
            {"name": "Done", "role": "Progress", "kind": "measure", "data_type": "double"},
            {"name": "Owner", "role": "Columns", "kind": "aggregation", "function": "Min", "data_type": "string"}],
        "rows": [
            ["Build", "Design", "2025-01-06", "2025-01-31", 1.0, "Ann"],
            ["Build", "Code", "2025-02-03", "2025-03-28", 0.4, "Bob"],
            ["Launch", "Review", "2025-04-01", null, null, "Ann"],
            ["Launch", "Ship", "2025-04-07", "2025-04-30", 0.0, "Cy"]]})
}

fn visual(gantt: Value, extra: Value) -> Value {
    let mut format = json!({"title": {"show": false}, "gantt": gantt});
    if let (Some(f), Value::Object(e)) = (format.as_object_mut(), extra) {
        f.extend(e);
    }
    json!({"name": "g", "type": "ganttChart", "x": 0, "y": 0, "width": 910, "height": 310,
           "format": format, "data": data(),
           "fields": [{"role": "Category", "kind": "column", "table": "T", "name": "Phase"},
                      {"role": "Task", "kind": "column", "table": "T", "name": "Task"},
                      {"role": "StartDate", "kind": "aggregation", "table": "T", "name": "Start", "function": "Min"},
                      {"role": "EndDate", "kind": "aggregation", "table": "T", "name": "End", "function": "Max"},
                      {"role": "Progress", "kind": "measure", "table": "T", "name": "Done"},
                      {"role": "Columns", "kind": "aggregation", "table": "T", "name": "Owner", "function": "Min"}]})
}

fn page(v: Value) -> Value {
    json!({"version": 1, "model": {"culture": "en-US", "tables": []},
           "report": {"theme": null, "pages": [{"name": "p1", "display_name": "Page 1", "width": 920, "height": 320, "visuals": [v]}]}})
}

fn run(s: &Value) -> PageImage {
    let fonts = FontBook::bundled_only();
    let o = RenderOptions {
        system_fonts: false,
        text_dump: true,
        hits: true,
        raw: true,
        ..RenderOptions::default()
    };
    render_page(s, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &o).unwrap()
}

/// Read from right to left, the list is at the right and time runs to the left; the places the app lays its
/// controls on say so.
#[test]
fn a_gantt_read_from_the_right_turns_its_list_and_its_time_line() {
    let mut v = visual(json!({}), json!({}));
    let middle = |img: &PageImage, text: &str| {
        let found = img.texts.iter().find(|t| t.text.contains(text));
        let t = found.unwrap_or_else(|| panic!("no {text}: {:?}", img.texts));
        t.x + t.w / 2.0
    };
    let view = |img: &PageImage| {
        img.hits.iter().find_map(|h| match &h.action {
            hits::HitAction::Menu(m) if m["kind"] == "gantt_view" => Some(m["reversed"].clone()),
            _ => None,
        })
    };
    let ltr = run(&page(v.clone()));
    v["rtl"] = json!(true);
    let rtl = run(&page(v));
    assert!(middle(&ltr, "Design") < middle(&ltr, "Ann"));
    assert!(middle(&rtl, "Design") > middle(&rtl, "Ann"));
    // the months of the time line, and the task's place in the visual
    let (early, late) = ("Feb", "Apr");
    assert!(middle(&ltr, early) < middle(&ltr, late));
    assert!(middle(&rtl, early) > middle(&rtl, late));
    let across = middle(&ltr, "Design") + middle(&rtl, "Design");
    assert!((across - 910.0).abs() < 2.0, "{across}");
    assert_eq!((view(&ltr), view(&rtl)), (Some(Value::Null), Some(json!(true))));
}

/// The body's layout as the renderer computes it (the body is the visual less 5 px of padding).
fn lay(v: &Value) -> gantt::Layout {
    let fonts = FontBook::bundled_only();
    let s = page(v.clone());
    let ctx = data::Ctx::new(&s, &fonts, None);
    let ds = data::dataset(v, &ctx);
    gantt::layout(v, &ds, 900.0, 300.0)
}

fn serial(iso: &str) -> f64 {
    gantt::serial(&json!(iso)).unwrap()
}

/// The (r, g, b) of page pixel (x, y), un-premultiplied over white.
fn px(img: &PageImage, x: f32, y: f32) -> (u8, u8, u8) {
    let i = ((y.round() as usize) * img.width as usize + x.round() as usize) * 4;
    (img.rgba[i], img.rgba[i + 1], img.rgba[i + 2])
}

fn lum((r, g, b): (u8, u8, u8)) -> u32 {
    u32::from(r) + u32::from(g) + u32::from(b)
}

/// As Desktop draws it: a line where a year begins whatever the gridlines, a summed column headed by its own name,
/// and its numbers at the left of their column.
#[test]
fn years_are_parted_and_a_summed_column_keeps_its_name() {
    let mut v = visual(
        json!({"axis": {"gridline_show": false, "auto_scale": false, "primary_unit": "month"}}),
        json!({}),
    );
    v["fields"][5] =
        json!({"role": "Columns", "kind": "aggregation", "table": "T", "name": "Pct", "function": "Sum"});
    v["data"]["columns"][5] =
        json!({"name": "Sum of Pct", "role": "Columns", "kind": "aggregation", "data_type": "double"});
    for (r, n) in [(0, 7.0), (1, 12.0), (2, 31.0), (3, 45.0)] {
        v["data"]["rows"][r][5] = json!(n);
    }
    v["data"]["rows"][3][3] = json!("2026-06-30");
    let img = run(&page(v.clone()));
    let at = |t: &str| {
        img.texts
            .iter()
            .find(|r| r.text.split('.').next() == Some(t))
            .unwrap_or_else(|| panic!("no {t}"))
            .x
    };
    assert!((at("Pct") - at("31")).abs() < 1.5 && (at("7") - at("45")).abs() < 1.5);
    // the line is the one place of the row's foot darker than its neighbours
    let l = lay(&v);
    let x = 5.0 + l.x_of(serial("2026-01-01"));
    let y = 5.0 + l.header_h + 4.5 * l.row_h;
    let dark = |x: f32| lum(px(&img, x, y));
    assert!(
        dark(x).min(dark(x - 1.0)) + 20 < dark(x - 5.0),
        "{} {}",
        dark(x),
        dark(x - 5.0)
    );
}

#[test]
fn lines_follow_the_categories_and_the_time_line_is_scaled() {
    let l = lay(&visual(json!({}), json!({})));
    let kinds: Vec<(usize, Value)> = l
        .lines
        .iter()
        .map(|x| (x.level, x.path.last().cloned().unwrap_or(Value::Null)))
        .collect();
    assert_eq!(
        kinds,
        vec![
            (0, json!("Build")),
            (1, json!("Design")),
            (1, json!("Code")),
            (0, json!("Launch")),
            (1, json!("Review")),
            (1, json!("Ship"))
        ]
    );
    assert!(matches!(
        l.lines[0].kind,
        gantt::Kind::Category {
            level: 0,
            collapsed: false
        }
    ));
    assert!(matches!(l.lines[2].kind, gantt::Kind::Task { row: 1 }));
    // a category spans its tasks
    assert_eq!(
        (l.lines[0].start, l.lines[0].end),
        (Some(serial("2025-01-06")), Some(serial("2025-03-28")))
    );
    // about 120 days on ~670 px: one month level, from the first start to the last end
    // (Desktop 2.160 does not widen it to whole months)
    assert_eq!(l.units, vec![gantt::Unit::Month]);
    assert_eq!(l.domain, Some((serial("2025-01-06"), serial("2025-04-30"))));
    // every column, the task's too, as wide as the others, the list as wide as its columns
    assert_eq!(l.detail_w, vec![l.task_w]);
    assert!(l.task_w > 150.0);
    assert!(l.chart_x > l.task_w + l.detail_w[0]);
    // bars from start to end, a milestone for the task without an end
    let (x, w) = l.bar(&l.lines[1]).unwrap();
    assert!((x - l.x_of(serial("2025-01-06"))).abs() < 0.01);
    assert!((x + w - l.x_of(serial("2025-01-31"))).abs() < 0.01);
    assert!(l.bar(&l.lines[4]).is_none());
    assert!((l.milestone(&l.lines[4]).unwrap() - l.x_of(serial("2025-04-01"))).abs() < 0.01);
    // rows one under the other below the header
    assert_eq!(l.lines[0].y, l.header_h);
    assert_eq!(l.lines[1].y, l.header_h + l.row_h);
    assert_eq!(l.cut, 0);
}

#[test]
fn units_bounds_and_inversion_from_the_axis_object() {
    let fixed = lay(&visual(
        json!({"axis": {"auto_scale": false, "primary_unit": "year", "secondary_unit": "month"}}),
        json!({}),
    ));
    // Desktop 2.160: the primary unit on the lower row, the secondary above it unless finer
    // (then the primary again) or unset (the primary); `secondaryUnit` 'none' keeps one row
    assert_eq!(fixed.units, vec![gantt::Unit::Year, gantt::Unit::Year]);
    let two = |sec: Value| {
        lay(&visual(
            json!({"axis": {"auto_scale": false, "primary_unit": "month", "secondary_unit": sec}}),
            json!({}),
        ))
        .units
    };
    assert_eq!(two(json!("year")), vec![gantt::Unit::Year, gantt::Unit::Month]);
    assert_eq!(two(Value::Null), vec![gantt::Unit::Month, gantt::Unit::Month]);
    let one = lay(&visual(
        json!({"axis": {"auto_scale": false, "primary_unit": "month", "secondary_unit": "none"}}),
        json!({}),
    ));
    assert_eq!(one.units, vec![gantt::Unit::Month]);
    assert!(fixed.header_h > one.header_h);
    let days = lay(&visual(
        json!({"axis": {"start": "2025-02-01", "end": "2025-02-21"}}),
        json!({}),
    ));
    assert_eq!(days.units, vec![gantt::Unit::Day]);
    assert_eq!(days.domain, Some((serial("2025-02-01"), serial("2025-02-21"))));
    let inv = lay(&visual(json!({"axis": {"invert": true}}), json!({})));
    assert!(inv.x_of(serial("2025-01-01")) > inv.x_of(serial("2025-04-01")));
    // labels: month names without the year, auto-scaled too (Desktop 2.160: "janv."); the
    // fixed levels' own words
    let img = run(&page(visual(json!({}), json!({}))));
    let t: Vec<String> = img.texts.iter().map(|r| r.text.clone()).collect();
    assert!(!t.iter().any(|x| x.contains("2025")), "{t:?}");
    for want in ["Jan", "Feb", "Apr", "Task", "Owner", "Design", "Bob", "Build"] {
        assert!(t.iter().any(|x| x == want), "{want} in {t:?}");
    }
    let img = run(&page(visual(
        json!({"axis": {"auto_scale": false, "primary_unit": "month", "format_month": "mmmm"}}),
        json!({}),
    )));
    let t: Vec<String> = img.texts.iter().map(|r| r.text.clone()).collect();
    for want in ["January", "March"] {
        assert!(t.iter().any(|x| x == want), "{want} in {t:?}");
    }
    // fixed month rows carry no year (Desktop 2.160: "janv.", "févr.")
    let img = run(&page(visual(
        json!({"axis": {"auto_scale": false, "primary_unit": "month", "secondary_unit": "none"}}),
        json!({}),
    )));
    let t: Vec<String> = img.texts.iter().map(|r| r.text.clone()).collect();
    assert!(t.iter().any(|x| x == "Feb"), "{t:?}");
    assert!(!t.iter().any(|x| x.contains("2025")), "{t:?}");
}

#[test]
fn every_column_takes_the_default_width_and_scrolls_under_the_panel() {
    // Desktop 2.160: `defaultColumnWidth` sizes the task column too and per-column widths were
    // not applied; `columnPanel.width` cuts the list, which scrolls under it
    let v = visual(
        json!({"column_headers": {"default_width": 92}}),
        json!({"gantt_widths": [{"column": 5, "width": 300}, {"column": 1, "width": 20}]}),
    );
    let l = lay(&v);
    assert_eq!((l.task_w, l.detail_w.clone()), (92.0, vec![92.0]));
    let cut = lay(&visual(
        json!({"column_headers": {"default_width": 92}, "column_panel": {"width": 120}}),
        json!({}),
    ));
    assert_eq!(cut.task_w, 92.0);
    assert_eq!((cut.panel, cut.list, l.list), (120.0, Some(184.0), None));
    assert!(cut.chart_x > 120.0 && cut.chart_x < l.chart_x);
}

/// A list wider than its panel is scrolled to its last column, and no text leaves the panel.
#[test]
fn a_task_list_wider_than_its_panel_scrolls() {
    let v = visual(
        json!({"column_headers": {"default_width": 92}, "column_panel": {"width": 120}}),
        json!({}),
    );
    let at = |across: f32| {
        let view = gantt::View {
            across,
            ..gantt::View::default()
        };
        (lay_in(&v, view), texts_with(&page(v.clone()), &[("g", view)]))
    };
    let ((start, first), (end, last)) = (at(0.0), at(1e9));
    assert_eq!((start.across, end.across), (0.0, 64.0));
    assert_eq!(start.chart_x, end.chart_x, "the time line stays");
    assert_ne!(first, last);
}

#[test]
fn time_labels_are_centred_in_their_unit() {
    let v = visual(
        json!({"axis": {"auto_scale": false, "primary_unit": "month", "secondary_unit": "none"}}),
        json!({}),
    );
    let l = lay(&v);
    let img = run(&page(v));
    let feb = img.texts.iter().find(|r| r.text == "Feb").unwrap();
    let mid = 5.0 + (l.x_of(serial("2025-02-01")) + l.x_of(serial("2025-03-01"))) / 2.0;
    let centre = feb.x + feb.w / 2.0;
    assert!((centre - mid).abs() < 2.0, "{centre} {mid}");
}

/// Power BI Desktop 2.160.1233.0 (2026-12-08) auto-scaled a Gantt to years at 44.2 px a month
/// and to months at 46.0 px.
#[test]
fn auto_scale_shows_months_from_about_45_px_a_month() {
    let (mut years, mut months) = (0, 0);
    for panel in (300..=800).step_by(4) {
        let l = lay(&visual(json!({"column_panel": {"width": panel}}), json!({})));
        let (lo, hi) = l.domain.unwrap();
        let per_month = l.chart_w / ((hi - lo) / 30.44) as f32;
        if per_month <= 44.2 {
            assert_eq!(l.units, vec![gantt::Unit::Year], "{per_month} px a month");
            years += 1;
        } else if (46.0..100.0).contains(&per_month) {
            assert_eq!(l.units, vec![gantt::Unit::Month], "{per_month} px a month");
            months += 1;
        }
    }
    assert!(years > 0 && months > 0, "{years} {months}");
}

/// The time line's partial first and last units get their label, cut to the part shown, when
/// the whole unit is wide enough: Power BI Desktop 2.160.1233.0 (2026-12-08) wrote "ja…" in
/// the 29 px shown of a 46 px January and "d…" in 26 px of a December.
#[test]
fn partial_first_and_last_units_are_labelled() {
    let v = visual(
        json!({"axis": {"auto_scale": false, "primary_unit": "month", "secondary_unit": "none",
                        "start": "2025-01-14", "end": "2025-04-18"},
               "column_panel": {"width": 720}}),
        json!({}),
    );
    let l = lay(&v);
    let x = |iso: &str| 5.0 + l.x_of(serial(iso));
    let jan = x("2025-02-01") - x("2025-01-14");
    let apr = x("2025-04-18") - x("2025-04-01");
    let full = x("2025-03-01") - x("2025-02-01");
    assert!(full >= 34.0 && jan < 34.0 && apr < 34.0, "{full} {jan} {apr}");
    let img = run(&page(v));
    let at = |a: f32, b: f32| {
        img.texts
            .iter()
            .filter(|r| r.y < l.header_h + 5.0 && r.x >= a - 1.0 && r.x + r.w <= b + 1.0)
            .map(|r| r.text.clone())
            .collect::<Vec<_>>()
    };
    let first = at(x("2025-01-14"), x("2025-02-01"));
    assert!(first.iter().any(|t| t.starts_with('J')), "{first:?}");
    let last = at(x("2025-04-01"), x("2025-04-18"));
    assert!(last.iter().any(|t| t.starts_with('A') || t == "…"), "{last:?}");
}

#[test]
fn units_too_narrow_have_no_label_and_wider_ones_are_cut() {
    // Desktop 2.160.1151.0 left months of 32.6 px blank and labelled those of 34.9 px, cutting
    // a 12 pt "janv." to "ja…" in 36 px; it drew no label at all at 23 px a month, and never
    // thinned the labels out
    let month = |panel: f64, tick: Option<f64>| {
        let mut g = json!({"axis": {"auto_scale": false, "primary_unit": "month", "secondary_unit": "none"},
                           "column_panel": {"width": panel}});
        if let Some(t) = tick {
            g["axis_tick"] = json!({"font_size": t});
        }
        let v = visual(g, json!({}));
        let l = lay(&v);
        let per_month = l.chart_w / ((l.domain.unwrap().1 - l.domain.unwrap().0) / 30.44) as f32;
        let img = run(&page(v));
        let t: Vec<String> = img.texts.iter().map(|r| r.text.clone()).collect();
        (per_month, t)
    };
    let (narrow, t) = month(780.0, Some(8.0));
    assert!(narrow < 32.0, "{narrow}");
    // nothing but the list's own texts: no month, whole or cut
    let list = [
        "Task", "Owner", "Build", "Design", "Ann", "Code", "Bob", "Launch", "Review", "Ship", "Cy",
    ];
    assert!(
        t.iter().all(|x| list.contains(&x.as_str())),
        "{t:?} at {narrow} px a month"
    );
    let (wide, t) = month(500.0, Some(8.0));
    assert!(wide > 60.0, "{wide}");
    for m in ["Feb", "Mar"] {
        assert!(
            t.iter().any(|x| x == m),
            "{m} missing from {t:?} at {wide} px a month"
        );
    }
    // 36 px a month at a large font: the labels cut, not dropped
    let (mid, t) = month(745.0, Some(20.0));
    assert!((34.0..40.0).contains(&mid), "{mid}");
    assert!(t.iter().any(|x| x.ends_with('…')), "{t:?} at {mid} px a month");
}

#[test]
fn category_rows_show_their_columns_evaluated_for_the_category() {
    // Desktop 2.160 shows each category's `Columns` measures in the category's filter context;
    // the engine sends them as `data.subtotals`, one level per category field
    let mut v = visual(json!({}), json!({}));
    v["data"]["subtotals"] = json!([{"rows": 1, "columns": 0, "data": [
        ["Build", null, "2025-01-06", "2025-03-28", 0.7, "Whole build"],
        ["Launch", null, "2025-04-01", "2025-04-30", 0.0, "Whole launch"]]}]);
    let img = run(&page(v));
    let t: Vec<String> = img.texts.iter().map(|r| r.text.clone()).collect();
    for want in ["Whole build", "Whole launch"] {
        assert!(t.iter().any(|x| x == want), "{want} in {t:?}");
    }
    // each on its category's line
    let y = |s: &str| img.texts.iter().find(|r| r.text == s).map(|r| r.y).unwrap();
    assert!((y("Whole build") - y("Build")).abs() < 2.0);
    assert!((y("Whole launch") - y("Launch")).abs() < 2.0);
}

#[test]
fn collapsed_categories_hide_their_tasks() {
    let one = lay(&visual(
        json!({}),
        json!({"gantt_rows": [{"path": [{"c": 0, "v": "build"}], "collapsed": true}]}),
    ));
    let names: Vec<Value> = one.lines.iter().filter_map(|l| l.path.last().cloned()).collect();
    assert_eq!(
        names,
        vec![json!("Build"), json!("Launch"), json!("Review"), json!("Ship")]
    );
    assert!(matches!(
        one.lines[0].kind,
        gantt::Kind::Category { collapsed: true, .. }
    ));
    // all collapsed, one opened again
    let all = lay(&visual(
        json!({"row": {"collapsed": true}}),
        json!({"gantt_rows": [{"path": [{"c": 0, "v": "Launch"}], "collapsed": false}]}),
    ));
    assert_eq!(all.lines.len(), 4);
    // without categories: tasks only, no indentation
    let mut flat = visual(json!({}), json!({}));
    flat["data"]["columns"][0]["role"] = json!("Tooltips");
    let l = lay(&flat);
    assert_eq!(l.lines.len(), 4);
    assert!(
        l.lines
            .iter()
            .all(|x| x.level == 0 && matches!(x.kind, gantt::Kind::Task { .. }))
    );
}

#[test]
fn bars_progress_milestones_and_shading_are_drawn_where_laid_out() {
    let v = visual(
        json!({"axis": {"shading_show": true, "gridline_show": false}}),
        json!({}),
    );
    let l = lay(&v);
    let img = run(&page(v));
    assert_eq!(img.visuals[0].status, "drawn", "{:?}", img.visuals[0].note);
    let (ox, oy) = (5.0, 5.0);
    let code = &l.lines[2];
    let cy = oy + code.y + l.row_h / 2.0;
    let (x, w) = l.bar(code).unwrap();
    // 40 % done: a light veil over the left part (Desktop 2.160: white, 70 % transparent)
    let done = px(&img, ox + x + w * 0.2, cy);
    let left = px(&img, ox + x + w * 0.8, cy);
    assert!(lum(done) > lum(left) + 60, "{done:?} {left:?}");
    assert!(lum(done) < 3 * 250, "{done:?}");
    // the milestone's centre is filled
    let review = &l.lines[4];
    let m = px(
        &img,
        ox + l.milestone(review).unwrap(),
        oy + review.y + l.row_h / 2.0,
    );
    assert!(lum(m) < 600, "{m:?}");
    // Saturday 8 February shaded, Wednesday 5 February not (Design's row: no bar there)
    let design = &l.lines[1];
    let y = oy + design.y + 3.0;
    let sat = px(&img, ox + l.x_of(serial("2025-02-08") + 0.5), y);
    let wed = px(&img, ox + l.x_of(serial("2025-02-05") + 0.5), y);
    assert!(lum(sat) < lum(wed), "{sat:?} {wed:?}");
    // the category row is tinted
    let cat = px(&img, ox + 60.0, oy + l.lines[0].y + 2.0);
    assert!(lum(cat) < 3 * 252, "{cat:?}");
}

#[test]
fn member_colours_colour_their_tasks_and_a_bar_colour_needs_its_switch() {
    let red = json!({"gantt_rows": [{"path": [{"c": 0, "v": "Launch"}], "color": "#E00000"}]});
    // `bar.color` without `customizeColor`: ignored (Desktop 2.160)
    let v = visual(json!({"bar": {"color": "#00A000"}}), red);
    let l = lay(&v);
    let img = run(&page(v));
    let at = |line: &gantt::Line| {
        let (x, w) = l.bar(line).unwrap();
        px(&img, 5.0 + x + w * 0.9, 5.0 + line.y + l.row_h / 2.0)
    };
    let ship = at(&l.lines[5]);
    assert!(ship.0 > 180 && ship.1 < 80 && ship.2 < 80, "{ship:?}");
    let code = at(&l.lines[2]);
    assert!(
        code.2 > 120 && code.0 < 100,
        "theme colour, not green or red: {code:?}"
    );
    // with the switch the bar colour wins
    let v = visual(
        json!({"bar": {"color": "#00A000", "customize_color": true}}),
        json!({}),
    );
    let l2 = lay(&v);
    let img2 = run(&page(v));
    let (x, w) = l2.bar(&l2.lines[2]).unwrap();
    let g = px(&img2, 5.0 + x + w * 0.9, 5.0 + l2.lines[2].y + l2.row_h / 2.0);
    assert!(g.1 > 140 && g.0 < 60, "{g:?}");
    // a category row has no bar of its own: its middle is only its light background
    let build = &l.lines[0];
    let (x, w) = l.bar(build).unwrap();
    let c = px(&img, 5.0 + x + w / 2.0, 5.0 + build.y + l.row_h / 2.0);
    assert!(lum(c) > 3 * 200, "{c:?}");
}

#[test]
fn a_task_click_selects_it_with_its_category_and_shows_its_fields() {
    let v = visual(json!({}), json!({}));
    let l = lay(&v);
    let img = run(&page(v));
    let code = &l.lines[2];
    let (x, w) = l.bar(code).unwrap();
    let h = hits::hit_at(&img.hits, 5.0 + x + w / 2.0, 5.0 + code.y + l.row_h / 2.0).unwrap();
    let a = h.action_for(false).unwrap();
    assert_eq!(a["action"], "select");
    assert_eq!(a["point"], json!([{"c": 0, "v": "Build"}, {"c": 1, "v": "Code"}]));
    let labels: Vec<&str> = h.tip.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(labels, vec!["Phase", "Task", "Start", "End", "Done", "Owner"]);
    // a category row selects its member (off its expand/collapse icon)
    let cat = &l.lines[3];
    let a = hits::hit_at(&img.hits, 60.0, 5.0 + cat.y + 4.0)
        .and_then(|h| h.action_for(false))
        .unwrap();
    assert_eq!(a["point"], json!([{"c": 0, "v": "Launch"}]));
    // a selected task dims the others
    let mut sel = visual(json!({}), json!({}));
    sel["interaction"] = json!({"selected": {"points": [[{"c": 1, "v": "Code"}]]}});
    let img2 = run(&page(sel));
    let design = &l.lines[1];
    let (dx, dw) = l.bar(design).unwrap();
    let at = (5.0 + dx + dw / 2.0, 5.0 + design.y + l.row_h / 2.0);
    assert!(lum(px(&img2, at.0, at.1)) > lum(px(&img, at.0, at.1)) + 60);
}

#[test]
fn rows_below_the_body_are_counted_and_hostile_snapshots_do_not_crash() {
    let mut many = visual(json!({}), json!({}));
    let rows: Vec<Value> = (0..1500)
        .map(|i| json!(["P", format!("T{i}"), "2025-01-01", "2025-01-09", 0.5, "x"]))
        .collect();
    many["data"]["rows"] = Value::Array(rows);
    let img = run(&page(many.clone()));
    assert!(
        img.visuals[0]
            .note
            .as_deref()
            .is_some_and(|n| n.contains("not drawn")),
        "{:?}",
        img.visuals[0].note
    );
    let l = lay(&many);
    assert!(l.lines.len() + l.cut <= gantt::MAX_ROWS + 1);
    // no task field: the labelled placeholder
    let mut no_task = visual(json!({}), json!({}));
    no_task["data"]["columns"][1]["role"] = json!("Tooltips");
    assert_eq!(run(&page(no_task)).visuals[0].status, "placeholder");
    // hostile values
    for (gantt, extra, rows) in [
        (
            json!({"axis": {"start": "x", "end": 1e300, "auto_scale": "no", "primary_unit": 5, "shading_show": true, "shading_days": [99, -1, "a"]},
                   "bar": {"height": -5, "corner_radius": 1e9}, "row": {"indent": "x", "toggle_type": 99}}),
            json!({"gantt_rows": [{"path": [{"c": 1e30, "v": {}}]}, 5], "gantt_widths": [{"column": 0, "width": -1}]}),
            json!([
                [null, null, "9999-99-99", "0000-01-01", "x", null],
                [],
                7,
                ["a", "b", -1e308, 1e308, 1e9, 1]
            ]),
        ),
        (
            json!({"axis": {"auto_scale": false, "primary_unit": "day", "start": "0100-01-01", "end": "9999-12-31", "position": "both"}}),
            json!({}),
            json!([["A", "B", "2025-01-01", "2025-01-02", 0.1, "x"]]),
        ),
    ] {
        let mut v = visual(gantt, extra);
        v["data"]["rows"] = rows;
        let _ = run(&page(v));
    }
}

/// The layout under the reader's `view`.
fn lay_in(v: &Value, view: gantt::View) -> gantt::Layout {
    let fonts = FontBook::bundled_only();
    let s = page(v.clone());
    let ctx = data::Ctx::new(&s, &fonts, None);
    let ds = data::dataset(v, &ctx);
    gantt::layout_in(v, &ds, 900.0, 300.0, view, Default::default())
}

/// A Gantt of `n` tasks without categories, a week each, one after the other.
fn many_tasks(n: usize) -> Value {
    let mut v = visual(json!({}), json!({}));
    v["data"]["columns"][0]["role"] = json!("Tooltips");
    let rows: Vec<Value> = (0..n)
        .map(|i| {
            let d = 1 + (i % 20);
            json!([
                "P",
                format!("T{i}"),
                format!("2025-03-{d:02}"),
                format!("2025-03-{:02}", d + 7),
                0.5,
                "x"
            ])
        })
        .collect();
    v["data"]["rows"] = Value::Array(rows);
    v
}

fn texts_with(s: &Value, views: &[(&str, gantt::View)]) -> Vec<String> {
    let fonts = FontBook::bundled_only();
    let o = RenderOptions {
        system_fonts: false,
        text_dump: true,
        hits: true,
        raw: true,
        gantt: views.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
        ..RenderOptions::default()
    };
    let img = render_page(s, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &o).unwrap();
    img.texts.iter().map(|r| r.text.clone()).collect()
}

#[test]
fn scrolling_reveals_the_tasks_below_the_visual() {
    let v = many_tasks(40);
    let top = lay_in(&v, gantt::View::default());
    let last = json!("T39");
    assert!(top.vbar && top.cut > 0, "more tasks than fit: a scroll bar");
    assert!(top.lines.iter().all(|l| l.path.last() != Some(&last)));
    // scrolled to the end (and past it: clamped), the last task shows and the first does not
    let end = lay_in(
        &v,
        gantt::View {
            first: 1000,
            ..gantt::View::default()
        },
    );
    assert!(end.first > 0 && end.cut == 0);
    assert_eq!(end.lines.last().and_then(|l| l.path.last()), Some(&last));
    assert!(end.lines.iter().all(|l| l.path.last() != Some(&json!("T0"))));
    assert_eq!(end.lines.len(), top.lines.len(), "the list stays full");
    // the lines start under the header whatever the scroll
    assert_eq!(end.lines.first().map(|l| l.y), Some(end.header_h));
    // drawn: the app's view state reaches the page
    let s = page(v);
    assert!(!texts_with(&s, &[]).contains(&"T39".to_string()));
    let scrolled = texts_with(
        &s,
        &[(
            "g",
            gantt::View {
                first: 1000,
                ..gantt::View::default()
            },
        )],
    );
    assert!(scrolled.contains(&"T39".to_string()), "{scrolled:?}");
    // a list that fits does not scroll
    let few = lay_in(
        &many_tasks(3),
        gantt::View {
            first: 5,
            ..gantt::View::default()
        },
    );
    assert!(!few.vbar && few.first == 0 && few.lines.len() == 3);
}

#[test]
fn zooming_narrows_the_time_line_and_moves_along_it() {
    let v = visual(json!({}), json!({}));
    let whole = lay_in(&v, gantt::View::default());
    let (a, b) = whole.domain.unwrap();
    let z = lay_in(
        &v,
        gantt::View {
            zoom: 8.0,
            ..gantt::View::default()
        },
    );
    let (lo, hi) = z.domain.unwrap();
    assert!(z.hbar && !whole.hbar);
    assert_eq!(z.full, whole.domain);
    assert!((hi - lo) < (b - a) / 6.0, "an eighth of the time line");
    assert!((lo - a).abs() < 1e-6, "at its start");
    // zoomed in, the axis auto-scales to a finer unit
    assert_eq!(whole.units, vec![gantt::Unit::Month]);
    assert_eq!(z.units, vec![gantt::Unit::Day]);
    // at the end of the time line
    let end = lay_in(
        &v,
        gantt::View {
            zoom: 4.0,
            at: 1.0,
            ..gantt::View::default()
        },
    );
    let (_, ehi) = end.domain.unwrap();
    assert!((ehi - b).abs() < 1e-6 && end.domain.unwrap().0 > lo);
    // a bar outside the window is not drawn into the task list
    let design = &end.lines[1];
    assert!(
        end.bar(design)
            .is_none_or(|(x, w)| x + w <= end.chart_x || x >= end.chart_x)
    );
    // hostile zooms: the whole time line, or at most MAX_ZOOM (a day at least)
    for zoom in [f32::NAN, -3.0, 0.0, 1.0] {
        assert_eq!(
            lay_in(
                &v,
                gantt::View {
                    zoom,
                    ..gantt::View::default()
                }
            )
            .domain,
            whole.domain
        );
    }
    let deep = lay_in(
        &v,
        gantt::View {
            zoom: f32::INFINITY,
            at: f32::NAN,
            ..gantt::View::default()
        },
    );
    assert_eq!(deep.domain, whole.domain);
    let deep = lay_in(
        &v,
        gantt::View {
            zoom: 1e9,
            at: 0.5,
            ..gantt::View::default()
        },
    );
    let (dlo, dhi) = deep.domain.unwrap();
    assert!(dhi - dlo >= 1.0 - 1e-9);
}

#[test]
fn the_expand_collapse_icon_sends_the_readers_toggle() {
    let v = visual(json!({}), json!({}));
    let l = lay(&v);
    let img = run(&page(v));
    let build = &l.lines[0];
    let a = hits::hit_at(&img.hits, 5.0 + 4.0 + 5.0, 5.0 + build.y + l.row_h / 2.0)
        .and_then(|h| h.action_for(false))
        .unwrap();
    assert_eq!(
        a,
        json!({"action": "gantt_toggle", "page": "p1", "visual": "g", "path": ["Build"], "collapsed": true})
    );
    // a collapsed one opens
    let shut = visual(
        json!({}),
        json!({"gantt_rows": [{"path": [{"c": 0, "v": "Build"}], "collapsed": true}]}),
    );
    let img = run(&page(shut));
    let a = hits::hit_at(&img.hits, 5.0 + 9.0, 5.0 + build.y + l.row_h / 2.0)
        .and_then(|h| h.action_for(false))
        .unwrap();
    assert_eq!(a["collapsed"], json!(false));
    // elsewhere on the row: the category's selection, as before
    let a = hits::hit_at(&img.hits, 5.0 + 80.0, 5.0 + build.y + l.row_h / 2.0)
        .and_then(|h| h.action_for(false))
        .unwrap();
    assert_eq!(a["action"], "select");
    // the view region the app lays its controls on
    let view = img
        .hits
        .iter()
        .find_map(|h| match &h.action {
            hits::HitAction::Menu(m) if m["kind"] == "gantt_view" => Some(m.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        (view["first"].clone(), view["total"].clone()),
        (json!(0), json!(4))
    );
}

fn run_today(s: &Value, today: Option<f64>) -> PageImage {
    let fonts = FontBook::bundled_only();
    let o = RenderOptions {
        system_fonts: false,
        hits: true,
        raw: true,
        today,
        ..RenderOptions::default()
    };
    render_page(s, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &o).unwrap()
}

#[test]
fn the_readers_today_is_a_line_across_the_rows_named_in_the_header() {
    let v = visual(
        json!({"axis": {"gridline_show": false, "auto_scale": false, "primary_unit": "month"}}),
        json!({}),
    );
    let l = lay(&v);
    let s = page(v);
    let today = serial("2025-02-20");
    let (ox, oy) = (5.0, 5.0);
    let x = ox + l.x_of(today + 0.5);
    // Review's row has nothing on 20 February
    let review = &l.lines[4];
    let y = oy + review.y + l.row_h / 2.0;
    let none = run_today(&s, None);
    let with = run_today(&s, Some(today));
    // the dashes may leave the row's middle blank: some pixel of the row's height is drawn
    let drawn = |img: &PageImage| {
        (0..l.row_h as i32)
            .map(|dy| lum(px(img, x, oy + review.y + dy as f32)))
            .min()
            .unwrap()
    };
    assert!(drawn(&with) + 60 < drawn(&none), "{y}");
    // its mark in the header band names it
    let h = hits::hit_at(&with.hits, x, oy + l.header_h - 3.0).unwrap();
    assert_eq!(h.tip, vec![("Today".to_string(), "2/20/2025".to_string())]);
    // a day off the time line draws nothing, as no today
    let off = run_today(&s, Some(serial("2030-01-01")));
    assert_eq!(off.rgba, none.rgba);
}
